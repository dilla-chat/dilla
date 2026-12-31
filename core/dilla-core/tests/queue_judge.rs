#![cfg(not(target_arch = "wasm32"))]

//! `DillaPublicGroup::judge_queue` against a real member: what it refuses is what a member's commit
//! fails on, and what it takes, a member commits.

use dilla_core::ids::{DeviceId, InstanceId, UserId};
use dilla_core::mls::*;
use dilla_core::public_group::*;
use openmls::messages::group_info::VerifiableGroupInfo;
use openmls::prelude::*;
use openmls::treesync::RatchetTree;
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::{OpenMlsRustCrypto, RustCrypto};
use openmls_traits::signatures::Signer as _;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tls_codec::{Deserialize as _, SecretVLBytes, Serialize as _};

fn provider() -> DillaProvider {
    let conn = rusqlite::Connection::open_in_memory().expect("sqlite");
    let p = DillaProvider::new(Arc::new(Mutex::new(conn)));
    p.storage().migrate().expect("migrate");
    p
}

fn identity(user: u8, device: u8) -> Vec<u8> {
    use dilla_core::identity::{CredentialIdentity, Kind, SignerTier, SskSigner, Tier, UmkSigner};
    let umk = UmkSigner::from_bytes(&[user; 32]);
    let ssk = SskSigner::from_bytes(&[user.wrapping_add(0x40); 32]);
    CredentialIdentity {
        v: 1,
        umk_pub: umk.public(),
        user_id: UserId::from_bytes([user; 16]),
        device_id: DeviceId::from_bytes([device; 16]),
        kind: Kind::User,
        tier: Tier::Native,
        signer_tier: SignerTier::Native,
        ssk_pub: ssk.public(),
        sig_umk_ssk: umk.sign_ssk(&ssk.public()),
        sig_ssk_dev: [0u8; 64],
    }
    .encode()
}

fn signer() -> SignatureKeyPair {
    SignatureKeyPair::new(CIPHERSUITE.signature_algorithm()).expect("keygen")
}

fn credential(user: u8, device: u8, keys: &SignatureKeyPair) -> CredentialWithKey {
    CredentialWithKey {
        credential: BasicCredential::new(identity(user, device)).into(),
        signature_key: keys.public().into(),
    }
}

fn hpke_key() -> Vec<u8> {
    let provider = OpenMlsRustCrypto::default();
    let ikm = provider.rand().random_vec(32).expect("random");
    provider
        .crypto()
        .derive_hpke_keypair(CIPHERSUITE.hpke_config(), &ikm)
        .expect("derive")
        .public
}

/// A KeyPackage written field by field (RFC 9420 §10), signed by its own key: a client's builder does
/// not build what these tests need.
struct Package {
    signer: Arc<SignatureKeyPair>,
    device: u8,
    init: Vec<u8>,
    encryption: Vec<u8>,
    suites: Vec<u16>,
    /// Seconds from now.
    life: (i64, i64),
    credentials: Vec<u16>,
}

impl Package {
    fn honest(device: u8) -> Self {
        Self {
            signer: Arc::new(signer()),
            device,
            init: hpke_key(),
            encryption: hpke_key(),
            suites: vec![1],
            life: (-60, 86_400 * 30),
            credentials: vec![1],
        }
    }

    fn build(&self) -> KeyPackage {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_secs();
        let mut leaf = Vec::new();
        vector(&mut leaf, &self.encryption);
        vector(&mut leaf, self.signer.public());
        leaf.extend(1u16.to_be_bytes());
        vector(&mut leaf, &identity(self.device, self.device));
        let lists = [
            &vec![1],
            &self.suites,
            &vec![0xf001],
            &vec![],
            &self.credentials,
        ];
        for list in lists {
            vector(
                &mut leaf,
                &list
                    .iter()
                    .flat_map(|v| v.to_be_bytes())
                    .collect::<Vec<_>>(),
            );
        }
        leaf.push(1);
        for at in [self.life.0, self.life.1] {
            leaf.extend(now.saturating_add_signed(at).to_be_bytes());
        }
        vector(&mut leaf, &[]);
        let signature = self.sign("LeafNodeTBS", &leaf);
        vector(&mut leaf, &signature);

        let mut kp = vec![0, 1, 0, 1];
        vector(&mut kp, &self.init);
        kp.extend(leaf);
        vector(&mut kp, &[]);
        let signature = self.sign("KeyPackageTBS", &kp);
        vector(&mut kp, &signature);
        KeyPackageIn::tls_deserialize_exact(&kp)
            .expect("the package decodes")
            .validate(&RustCrypto::default(), ProtocolVersion::Mls10)
            .expect("the package is valid on its own")
    }

    fn sign(&self, label: &str, content: &[u8]) -> Vec<u8> {
        let mut message = Vec::new();
        vector(&mut message, format!("MLS 1.0 {label}").as_bytes());
        vector(&mut message, content);
        self.signer.sign(&message).expect("sign")
    }
}

fn vector(out: &mut Vec<u8>, bytes: &[u8]) {
    match bytes.len() {
        n @ 0..64 => out.push(n as u8),
        n => out.extend((n as u16 | 1 << 14).to_be_bytes()),
    }
    out.extend(bytes);
}

/// Alice and Bob in a text group, and the delivery service's view of it.
struct Room {
    alice_p: DillaProvider,
    alice_signer: SignatureKeyPair,
    alice: DillaGroup,
    bob_p: DillaProvider,
    bob_signer: SignatureKeyPair,
    instance: SignatureKeyPair,
    ds: DillaPublicGroup,
    group_id: GroupId,
}

fn message(out: &MlsMessageOut) -> MlsMessageIn {
    MlsMessageIn::tls_deserialize_exact(out.tls_serialize_detached().expect("serialize"))
        .expect("deserialize")
}

fn protocol(out: &MlsMessageOut) -> ProtocolMessage {
    message(out).try_into_protocol_message().expect("protocol")
}

fn room() -> Room {
    let (alice_p, bob_p) = (provider(), provider());
    let (alice_signer, bob_signer, instance) = (signer(), signer(), signer());
    alice_signer.store(alice_p.storage()).expect("store");
    bob_signer.store(bob_p.storage()).expect("store");
    let group_id = GroupId::from_slice(&[0x44; 16]);
    let instance_id = InstanceId::from_bytes([0x11; 16]);
    let binding = DillaBinding {
        v: 1,
        instance_id,
        community_id: None,
        target_id: [0x33; 16],
        kind: GroupKind::Text,
        policy_version: 1,
        e2ee_version: 1,
        media_version: GroupKind::Text.media_version(),
    };
    let mut alice = DillaGroup::create(
        &alice_p,
        &alice_signer,
        credential(0xaa, 0x01, &alice_signer),
        group_id.clone(),
        binding.clone(),
        Some(external_senders(instance.public().into(), &instance_id)),
    )
    .expect("create");
    let bob_kp = build_key_package(
        &bob_p,
        &bob_signer,
        credential(0xbb, 0x02, &bob_signer),
        false,
    )
    .expect("key package");
    let bundle = alice
        .add_members(&alice_p, &alice_signer, &[bob_kp.key_package().clone()])
        .expect("add");
    alice.merge_pending_commit(&alice_p).expect("merge");
    let MlsMessageBodyIn::Welcome(welcome) = message(&bundle.welcomes[0].1).extract() else {
        panic!("a Welcome");
    };
    DillaGroup::join_from_welcome(
        &bob_p,
        welcome,
        alice.export_ratchet_tree().into(),
        &binding,
    )
    .expect("join");
    let info = alice
        .export_group_info(&alice_p, &alice_signer)
        .expect("info");
    let MlsMessageBodyIn::GroupInfo(info) = message(&info).extract() else {
        panic!("a GroupInfo");
    };
    let (ds, _) = DillaPublicGroup::from_external(
        &RustCrypto::default(),
        alice.export_ratchet_tree().into(),
        info,
    )
    .expect("from_external");
    Room {
        alice_p,
        alice_signer,
        alice,
        bob_p,
        bob_signer,
        instance,
        ds,
        group_id,
    }
}

impl Room {
    fn add(&self, package: &Package) -> MlsMessageOut {
        external_propose_add(
            package.build(),
            self.group_id.clone(),
            GroupEpoch::from(self.ds.epoch()),
            &self.instance,
        )
        .expect("external Add")
    }

    fn queue(&mut self, proposal: &MlsMessageOut) -> Vec<u8> {
        self.ds
            .queue_proposal(&RustCrypto::default(), protocol(proposal))
            .expect("queue_proposal")
    }

    /// Queues the proposals at the instance and judges them all.
    fn judge(&mut self, proposals: &[MlsMessageOut]) -> Vec<QueueVerdict> {
        let refs: Vec<Vec<u8>> = proposals.iter().map(|p| self.queue(p)).collect();
        let judged: Vec<QueuedRef<'_>> = refs
            .iter()
            .map(|reference| QueuedRef {
                reference,
                rehearsed: false,
            })
            .collect();
        self.ds.judge_queue(true, &judged).expect("judge_queue")
    }

    /// Alice takes the proposals and commits: whether she can, and whether the instance takes it.
    fn alice_commits(&mut self, proposals: &[&MlsMessageOut]) -> bool {
        for p in proposals {
            match self.alice.process_message(&self.alice_p, protocol(p)) {
                Ok(DillaProcessed::Proposal(p)) => self
                    .alice
                    .store_pending_proposal(&self.alice_p, *p)
                    .expect("store_pending_proposal"),
                other => panic!("Alice does not take the proposal: {other:?}"),
            }
        }
        let Ok(bundle) = self.alice.self_update(&self.alice_p, &self.alice_signer) else {
            return false;
        };
        let processed = self
            .ds
            .process_message(&RustCrypto::default(), protocol(&bundle.commit))
            .expect("the instance takes the commit");
        assert!(matches!(processed, PublicProcessed::StagedCommit { .. }));
        true
    }
}

type Change = fn(&mut Package, &Package, &[u8]);

/// What is wrong with the package itself, or against a member; `first` is not at fault.
const REFUSED: &[(&str, Change)] = &[
    ("no suite 1", |p, _, _| p.suites = vec![2, 3]),
    ("no basic credentials", |p, _, _| p.credentials = vec![2]),
    ("an unusable init key", |p, _, _| p.init = vec![0; 32]),
    ("a member's encryption key", |p, _, member| {
        p.encryption = member.to_vec();
    }),
    ("a member's encryption key as init key", |p, _, member| {
        p.init = member.to_vec();
    }),
];

/// What two queued packages may not share.
const SHARED: &[(&str, Change)] = &[
    ("the encryption key before it", |p, first, _| {
        p.encryption = first.encryption.clone();
    }),
    ("the init key before it", |p, first, _| {
        p.init = first.init.clone();
    }),
    ("the signature key before it", |p, first, _| {
        p.signer = first.signer.clone();
    }),
    ("the encryption key before it as init key", |p, first, _| {
        p.init = first.encryption.clone();
    }),
];

fn bobs_encryption_key(room: &Room) -> Vec<u8> {
    room.ds
        .leaf(LeafNodeIndex::new(1))
        .expect("Bob's leaf")
        .encryption_key()
        .tls_serialize_detached()
        .expect("serialize")[1..]
        .to_vec()
}

#[test]
fn what_is_refused_is_what_a_member_cannot_commit() {
    for (name, change) in REFUSED {
        let mut with = room();
        let first = Package::honest(0xc1);
        let mut second = Package::honest(0xc2);
        change(&mut second, &first, &bobs_encryption_key(&with));
        let proposals = [with.add(&first), with.add(&second)];
        let verdicts = with.judge(&proposals);
        assert_eq!(verdicts[0], QueueVerdict::Fits, "{name}");
        assert!(matches!(verdicts[1], QueueVerdict::Refused(_)), "{name}");
        assert!(
            with.alice_commits(&[&proposals[0]]),
            "{name}: a member who was not handed the refused Add commits the other"
        );

        let mut with = room();
        let mut second = Package::honest(0xc2);
        change(&mut second, &first, &bobs_encryption_key(&with));
        let proposals = [with.add(&first), with.add(&second)];
        assert!(
            !with.alice_commits(&[&proposals[0], &proposals[1]]),
            "{name}: the control: a member commits it"
        );
    }
}

/// Members hold what they were handed until the epoch ends, so the instance asks before it hands out the
/// second.
#[test]
fn of_two_queued_adds_that_share_a_key_neither_fits() {
    for (name, change) in SHARED {
        let mut with = room();
        let first = Package::honest(0xc1);
        let mut second = Package::honest(0xc2);
        change(&mut second, &first, &[]);
        let proposals = [with.add(&first), with.add(&second)];
        assert_eq!(
            with.judge(&proposals[..1]),
            [QueueVerdict::Fits],
            "{name}: the first alone"
        );
        for verdict in with.judge(&proposals) {
            assert!(matches!(verdict, QueueVerdict::Refused(_)), "{name}");
        }
        assert!(
            !with.alice_commits(&[&proposals[0], &proposals[1]]),
            "{name}: the control: a member commits both"
        );
    }
}

/// A package whose life has ended since it was queued is told from one that never fits.
#[test]
fn a_package_out_of_its_life_has_a_verdict_of_its_own() {
    let mut with = room();
    let mut package = Package::honest(0xc1);
    package.life = (-60, 5);
    let add = with.add(&package);
    let reference = with.queue(&add);
    std::thread::sleep(std::time::Duration::from_secs(6));
    let judged = [QueuedRef {
        reference: &reference,
        rehearsed: false,
    }];
    assert_eq!(
        with.ds.judge_queue(true, &judged).expect("judge_queue"),
        [QueueVerdict::OutOfLife]
    );
    let mut room = room();
    let mut package = Package::honest(0xc1);
    package.suites = vec![2];
    let add = room.add(&package);
    assert!(matches!(room.judge(&[add])[0], QueueVerdict::Refused(_)));
}

/// An Add that the instance withdrew and issues again has the same bytes: the instance and a member hold
/// it once.
#[test]
fn an_add_that_comes_twice_counts_once() {
    let mut room = room();
    let add = room.add(&Package::honest(0xc1));
    room.judge(core::slice::from_ref(&add));
    assert_eq!(
        room.judge(core::slice::from_ref(&add)),
        [QueueVerdict::Fits]
    );
    assert!(room.alice_commits(&[&add, &add]));
}

/// The question asked of one proposal counts what else is queued, and asked against the members alone
/// it does not.
#[test]
fn an_add_is_held_against_every_other_add_in_the_queue() {
    let mut room = room();
    let first = Package::honest(0xc1);
    let mut second = Package::honest(0xc2);
    second.encryption = first.encryption.clone();
    let proposals = [room.add(&first), room.add(&second)];
    room.judge(&proposals);
    let reference = room.queue(&proposals[1]);
    let judged = [QueuedRef {
        reference: &reference,
        rehearsed: false,
    }];
    assert!(matches!(
        room.ds.judge_queue(true, &judged).expect("judge_queue")[0],
        QueueVerdict::Refused(_)
    ));
    assert_eq!(
        room.ds.judge_queue(false, &judged).expect("judge_queue"),
        [QueueVerdict::Fits]
    );
}

/// A key occurs once in a tree, in a leaf or in a parent.
#[test]
fn the_key_of_a_parent_node_is_refused() {
    for init in [false, true] {
        let mut room = room();
        let key = parent_keys(&room.ds.export_ratchet_tree())[0].clone();
        let mut package = Package::honest(0xc1);
        if init {
            package.init = key;
        } else {
            package.encryption = key;
        }
        let add = room.add(&package);
        assert!(matches!(room.judge(&[add])[0], QueueVerdict::Refused(_)));
    }
}

fn parent_keys(tree: &RatchetTree) -> Vec<Vec<u8>> {
    tree.parents()
        .map(|node| node.tls_serialize_detached().expect("serialize")[1..33].to_vec())
        .collect()
}

/// Alice's provider, with one of the key pairs that OpenMLS derives given another public key.
struct Altered<'a> {
    inner: &'a DillaProvider,
    crypto: AlteredCrypto,
}

struct AlteredCrypto {
    inner: RustCrypto,
    derived: AtomicUsize,
    at: usize,
    key: Vec<u8>,
}

impl<'a> Altered<'a> {
    fn new(inner: &'a DillaProvider, at: usize, key: &[u8]) -> Self {
        Self {
            inner,
            crypto: AlteredCrypto {
                inner: RustCrypto::default(),
                derived: AtomicUsize::new(0),
                at,
                key: key.to_vec(),
            },
        }
    }
}

impl OpenMlsProvider for Altered<'_> {
    type CryptoProvider = AlteredCrypto;
    type RandProvider = RustCrypto;
    type StorageProvider = <DillaProvider as OpenMlsProvider>::StorageProvider;

    fn storage(&self) -> &Self::StorageProvider {
        self.inner.storage()
    }

    fn crypto(&self) -> &Self::CryptoProvider {
        &self.crypto
    }

    fn rand(&self) -> &Self::RandProvider {
        &self.crypto.inner
    }
}

impl OpenMlsCrypto for AlteredCrypto {
    fn derive_hpke_keypair(
        &self,
        config: HpkeConfig,
        ikm: &[u8],
    ) -> Result<HpkeKeyPair, CryptoError> {
        let mut pair = self.inner.derive_hpke_keypair(config, ikm)?;
        if self.derived.fetch_add(1, Ordering::Relaxed) == self.at {
            pair.public.clone_from(&self.key);
        }
        Ok(pair)
    }

    fn supports(&self, suite: Ciphersuite) -> Result<(), CryptoError> {
        self.inner.supports(suite)
    }

    fn supported_ciphersuites(&self) -> Vec<Ciphersuite> {
        self.inner.supported_ciphersuites()
    }

    fn hkdf_extract(
        &self,
        hash: HashType,
        salt: &[u8],
        ikm: &[u8],
    ) -> Result<SecretVLBytes, CryptoError> {
        self.inner.hkdf_extract(hash, salt, ikm)
    }

    fn hmac(&self, hash: HashType, key: &[u8], data: &[u8]) -> Result<SecretVLBytes, CryptoError> {
        self.inner.hmac(hash, key, data)
    }

    fn hkdf_expand(
        &self,
        hash: HashType,
        prk: &[u8],
        info: &[u8],
        len: usize,
    ) -> Result<SecretVLBytes, CryptoError> {
        self.inner.hkdf_expand(hash, prk, info, len)
    }

    fn hash(&self, hash: HashType, data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.inner.hash(hash, data)
    }

    fn aead_encrypt(
        &self,
        alg: AeadType,
        key: &[u8],
        data: &[u8],
        nonce: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        self.inner.aead_encrypt(alg, key, data, nonce, aad)
    }

    fn aead_decrypt(
        &self,
        alg: AeadType,
        key: &[u8],
        data: &[u8],
        nonce: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        self.inner.aead_decrypt(alg, key, data, nonce, aad)
    }

    fn signature_key_gen(&self, alg: SignatureScheme) -> Result<(Vec<u8>, Vec<u8>), CryptoError> {
        self.inner.signature_key_gen(alg)
    }

    fn verify_signature(
        &self,
        alg: SignatureScheme,
        data: &[u8],
        key: &[u8],
        signature: &[u8],
    ) -> Result<(), CryptoError> {
        self.inner.verify_signature(alg, data, key, signature)
    }

    fn sign(&self, alg: SignatureScheme, data: &[u8], key: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.inner.sign(alg, data, key)
    }

    fn hpke_seal(
        &self,
        config: HpkeConfig,
        key: &[u8],
        info: &[u8],
        aad: &[u8],
        text: &[u8],
    ) -> Result<HpkeCiphertext, CryptoError> {
        self.inner.hpke_seal(config, key, info, aad, text)
    }

    fn hpke_open(
        &self,
        config: HpkeConfig,
        input: &HpkeCiphertext,
        key: &[u8],
        info: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        self.inner.hpke_open(config, input, key, info, aad)
    }

    fn hpke_setup_sender_and_export(
        &self,
        config: HpkeConfig,
        key: &[u8],
        info: &[u8],
        context: &[u8],
        len: usize,
    ) -> Result<(KemOutput, ExporterSecret), CryptoError> {
        self.inner
            .hpke_setup_sender_and_export(config, key, info, context, len)
    }

    fn hpke_setup_receiver_and_export(
        &self,
        config: HpkeConfig,
        enc: &[u8],
        key: &[u8],
        info: &[u8],
        context: &[u8],
        len: usize,
    ) -> Result<ExporterSecret, CryptoError> {
        self.inner
            .hpke_setup_receiver_and_export(config, enc, key, info, context, len)
    }
}

/// The key pairs of a commit in the order OpenMLS derives them, a member's and a joiner's alike.
const PATH_NODE: usize = 0;
const LEAF: usize = 1;

fn alice_commits_with(room: &Room, at: usize, key: &[u8]) -> (MlsGroup, MlsMessageOut) {
    let mut alice = MlsGroup::load(room.alice_p.storage(), &room.group_id)
        .expect("load")
        .expect("alice's group");
    let provider = Altered::new(&room.alice_p, at, key);
    let commit = alice
        .self_update(&provider, &room.alice_signer, LeafNodeParameters::default())
        .expect("self_update")
        .into_commit();
    (alice, commit)
}

fn bad_keys(room: &Room) -> [(&'static str, Vec<u8>); 4] {
    [
        ("a key of zeros", vec![0; 32]),
        ("a key of 31 bytes", vec![9; 31]),
        ("a member's key", bobs_encryption_key(room)),
        (
            "a parent's key",
            parent_keys(&room.ds.export_ratchet_tree())[0].clone(),
        ),
    ]
}

fn takes(ds: &DillaPublicGroup, commit: &MlsMessageOut) -> bool {
    ds.process_message(&RustCrypto::default(), protocol(commit))
        .is_ok_and(|p| matches!(p, PublicProcessed::StagedCommit { .. }))
}

/// Each case in a room of its own, since Alice's side moves on with her commit.
#[test]
fn a_commit_brings_only_new_keys_that_the_others_can_encrypt_to() {
    for at in [PATH_NODE, LEAF] {
        for case in 0..4 {
            let room = room();
            let (name, key) = &bad_keys(&room)[case];
            let (_, commit) = alice_commits_with(&room, at, key);
            assert!(!takes(&room.ds, &commit), "{name} at {at}");
        }
        let room = room();
        let (_, commit) = alice_commits_with(&room, at, &hpke_key());
        assert!(takes(&room.ds, &commit), "the control: a new key at {at}");
    }
}

/// The joiner's commit brings a path too.
#[test]
fn a_joiners_commit_is_asked_the_same() {
    let room = room();
    let join = |at: usize, key: &[u8]| {
        let (joiner_p, joiner) = (provider(), signer());
        let info = room
            .alice
            .export_group_info(&room.alice_p, &room.alice_signer)
            .expect("info");
        let MlsMessageBodyIn::GroupInfo(info) = message(&info).extract() else {
            panic!("a GroupInfo");
        };
        let altered = Altered::new(&joiner_p, at, key);
        MlsGroup::external_commit_builder()
            .with_ratchet_tree(room.alice.export_ratchet_tree().into())
            .with_config(join_config(GroupKind::Text))
            .build_group(&altered, info, credential(0xdd, 0x04, &joiner))
            .expect("build_group")
            .leaf_node_parameters(
                LeafNodeParameters::builder()
                    .with_capabilities(leaf_capabilities())
                    .build(),
            )
            .load_psks(joiner_p.storage())
            .expect("load_psks")
            .build(altered.rand(), altered.crypto(), &joiner, |_| true)
            .expect("build")
            .finalize(&altered)
            .expect("finalize")
            .1
            .into_commit()
    };
    for at in [PATH_NODE, LEAF] {
        for (name, key) in bad_keys(&room) {
            assert!(!takes(&room.ds, &join(at, &key)), "{name} at {at}");
        }
        assert!(
            takes(&room.ds, &join(at, &hpke_key())),
            "the control: a new key at {at}"
        );
    }
}

/// What the instance asks of a whole tree that a member uploads, and of the ones it holds.
#[test]
fn a_node_that_nobody_can_encrypt_to_is_counted() {
    for at in [PATH_NODE, LEAF] {
        let room = room();
        assert_eq!(room.ds.broken_nodes(&RustCrypto::default()), 0);
        let (mut alice, _) = alice_commits_with(&room, at, &[0; 32]);
        alice.merge_pending_commit(&room.alice_p).expect("merge");
        let info = alice
            .export_group_info(&RustCrypto::default(), &room.alice_signer, false)
            .expect("info");
        let MlsMessageBodyIn::GroupInfo(info) = message(&info).extract() else {
            panic!("a GroupInfo");
        };
        let (ds, _) = DillaPublicGroup::from_external(
            &RustCrypto::default(),
            alice.export_ratchet_tree().into(),
            info,
        )
        .expect("from_external");
        assert_eq!(ds.broken_nodes(&RustCrypto::default()), 1);
    }
}

/// The GroupInfo that a device joins by: what a member writes serves, and nothing else.
#[test]
fn a_group_info_serves_when_a_device_can_join_by_it() {
    let room = room();
    let alice = MlsGroup::load(room.alice_p.storage(), &room.group_id)
        .expect("load")
        .expect("alice's group");
    let export = |at: usize, key: &[u8], with_tree: bool| {
        let altered = Altered::new(&room.alice_p, at, key);
        let info = alice
            .export_group_info(altered.crypto(), &room.alice_signer, with_tree)
            .expect("info");
        let MlsMessageBodyIn::GroupInfo(info) = message(&info).extract() else {
            panic!("a GroupInfo");
        };
        info
    };
    let serves = |info: &VerifiableGroupInfo, signer: u32| {
        room.ds
            .group_info_serves(&RustCrypto::default(), info, signer)
            .expect("group_info_serves")
    };
    let honest = export(usize::MAX, &[], false);
    assert!(serves(&honest, 0));
    assert!(!serves(&honest, 1), "it names another signer");
    assert!(!serves(&export(0, &[0; 32], false), 0), "a key of zeros");
    assert!(
        !serves(&export(usize::MAX, &[], true), 0),
        "a tree of its own"
    );

    // The signature (its length takes two bytes) and the signer follow the tag.
    let mut bytes = honest.tls_serialize_detached().expect("serialize");
    let end = bytes.len() - 66 - 4;
    bytes[end - 1] ^= 1;
    let other = VerifiableGroupInfo::tls_deserialize_exact(&bytes).expect("deserialize");
    assert!(!serves(&other, 0), "another confirmation tag");
}

/// The encryption key has to be one that others can encrypt to.
#[test]
fn an_encryption_key_that_nobody_can_encrypt_to_is_refused() {
    let mut room = room();
    let mut package = Package::honest(0xc1);
    package.encryption = vec![0; 32];
    let add = room.add(&package);
    assert!(matches!(room.judge(&[add])[0], QueueVerdict::Refused(_)));
}

#[test]
fn a_reference_the_queue_does_not_hold_is_missing() {
    let room = room();
    let judged = [QueuedRef {
        reference: &[7; 32],
        rehearsed: false,
    }];
    assert_eq!(
        room.ds.judge_queue(true, &judged).expect("judge_queue"),
        [QueueVerdict::Missing]
    );
}

/// An Add never waits for a member's Update, not even one with the Add's own key.
#[test]
fn an_update_is_refused_and_does_not_stand_in_the_way_of_an_add() {
    let mut room = room();
    let mut bob = MlsGroup::load(room.bob_p.storage(), &room.group_id)
        .expect("load")
        .expect("bob's group");
    let (update, _) = bob
        .propose_self_update(&room.bob_p, &room.bob_signer, LeafNodeParameters::default())
        .expect("propose_self_update");
    let bytes = update.tls_serialize_detached().expect("serialize");
    let signature_key = room.bob_signer.public();
    let at = bytes
        .windows(32)
        .position(|w| w == signature_key)
        .expect("the Update carries Bob's signature key");
    let mut package = Package::honest(0xc1);
    package.encryption = bytes[at - 33..at - 1].to_vec();
    let add = room.add(&package);
    let verdicts = room.judge(&[update, add]);
    assert!(matches!(verdicts[0], QueueVerdict::Refused(_)));
    assert_eq!(verdicts[1], QueueVerdict::Fits);
}

#[test]
fn the_state_says_when_a_leaf_ends_and_whose_context_it_is() {
    let room = room();
    assert!(room.ds.context_is_dillas());
    let members = room.ds.members();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0].not_after, None, "Alice committed since");
    assert!(
        members[1].not_after.is_some(),
        "Bob holds his KeyPackage's leaf"
    );
}

/// The keys that may occur once, counted anew for every question: the rule that `judge_queue` follows
/// with the keys it has kept from the calls before.
#[derive(Default)]
struct CountedAnew {
    signature: BTreeMap<Vec<u8>, usize>,
    hpke: BTreeMap<Vec<u8>, usize>,
}

impl CountedAnew {
    fn of(ds: &DillaPublicGroup) -> Self {
        let mut counted = Self::default();
        for leaf in ds
            .members()
            .iter()
            .map(|m| LeafNodeIndex::new(m.leaf_index))
        {
            let leaf = ds.leaf(leaf).expect("a member's leaf");
            counted.leaf(leaf);
        }
        for key in parent_keys(&ds.export_ratchet_tree()) {
            *counted.hpke.entry(key).or_default() += 1;
        }
        counted
    }

    fn leaf(&mut self, leaf: &LeafNode) {
        let signature = leaf.signature_key().as_slice().to_vec();
        *self.signature.entry(signature).or_default() += 1;
        *self.hpke.entry(encryption_key(leaf)).or_default() += 1;
    }

    fn package(&mut self, kp: &KeyPackage) {
        self.leaf(kp.leaf_node());
        let init = kp.hpke_init_key().as_slice().to_vec();
        *self.hpke.entry(init).or_default() += 1;
    }

    fn fits(&self, kp: &KeyPackage, own: usize) -> bool {
        let once = |keys: &BTreeMap<Vec<u8>, usize>, key: &[u8]| {
            keys.get(key).copied().unwrap_or_default() <= own
        };
        let (init, encryption) = (
            kp.hpke_init_key().as_slice(),
            encryption_key(kp.leaf_node()),
        );
        once(&self.signature, kp.leaf_node().signature_key().as_slice())
            && init != encryption
            && once(&self.hpke, init)
            && once(&self.hpke, &encryption)
    }
}

fn encryption_key(leaf: &LeafNode) -> Vec<u8> {
    leaf.encryption_key()
        .tls_serialize_detached()
        .expect("serialize")[1..]
        .to_vec()
}

/// A proposal the instance's queue holds, as the test made it. `kp` is `None` for a Remove.
struct Held {
    reference: Vec<u8>,
    message: MlsMessageOut,
    kp: Option<KeyPackage>,
}

struct Numbers(u64);

impl Numbers {
    /// xorshift64, so that a seed that fails can be run again.
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// A group whose queue changes at random. `packages` is every package that was ever proposed.
struct Changing {
    room: Room,
    held: Vec<Held>,
    packages: Vec<Package>,
    numbers: Numbers,
    refused: usize,
    merged: usize,
}

impl Changing {
    fn hold(&mut self, message: MlsMessageOut, kp: Option<KeyPackage>) {
        let reference = self.room.queue(&message);
        if self.held.iter().all(|h| h.reference != reference) {
            self.held.push(Held {
                reference,
                message,
                kp,
            });
        }
    }

    fn add(&mut self, package: Package) {
        let kp = package.build();
        let message = external_propose_add(
            kp.clone(),
            self.room.group_id.clone(),
            GroupEpoch::from(self.room.ds.epoch()),
            &self.room.instance,
        )
        .expect("external Add");
        self.hold(message, Some(kp));
        self.packages.push(package);
    }

    fn unqueue(&mut self, at: usize) {
        let held = self.held.swap_remove(at);
        let bytes = tls_codec::VLBytes::from(held.reference)
            .tls_serialize_detached()
            .expect("serialize");
        let reference = openmls::ciphersuite::hash_ref::ProposalRef::tls_deserialize_exact(bytes)
            .expect("a reference");
        self.room.ds.remove_proposal(&reference).expect("remove");
    }

    fn load_again(&mut self, state: &[u8]) {
        self.room.ds =
            DillaPublicGroup::import_state(state, &self.room.group_id).expect("import_state");
    }

    /// Alice commits what fits. `lands` says whether the instance keeps the commit: if not, its handle
    /// is thrown away with the merged tree and loaded from the state before.
    fn commit(&mut self, lands: bool) {
        for at in (0..self.held.len()).rev() {
            let reference = self.held[at].reference.clone();
            if self.verdicts(&self.room.ds, true, &[&reference])[0] != QueueVerdict::Fits {
                self.unqueue(at);
            }
        }
        let before = self.room.ds.export_state();
        let room = &mut self.room;
        for held in &self.held {
            let Ok(DillaProcessed::Proposal(p)) = room
                .alice
                .process_message(&room.alice_p, protocol(&held.message))
            else {
                panic!("Alice does not take the proposal");
            };
            room.alice
                .store_pending_proposal(&room.alice_p, *p)
                .expect("store_pending_proposal");
        }
        let bundle = room
            .alice
            .self_update(&room.alice_p, &room.alice_signer)
            .expect("Alice commits what fits");
        let Ok(PublicProcessed::StagedCommit { staged, .. }) = room
            .ds
            .process_message(&RustCrypto::default(), protocol(&bundle.commit))
        else {
            panic!("the instance takes the commit");
        };
        self.agree(); // the commit is read and not yet merged
        self.room.ds.merge_commit(*staged).expect("merge");
        self.held.clear();
        self.agree();
        if !lands {
            self.load_again(&before);
        }
        // Alice's commit stands either way: the instance reads it again when it was thrown away.
        self.room
            .alice
            .merge_pending_commit(&self.room.alice_p)
            .expect("merge");
        if !lands {
            let Ok(PublicProcessed::StagedCommit { staged, .. }) = self
                .room
                .ds
                .process_message(&RustCrypto::default(), protocol(&bundle.commit))
            else {
                panic!("the instance takes the commit again");
            };
            self.room.ds.merge_commit(*staged).expect("merge");
        }
        self.merged += 1;
    }

    fn step(&mut self) {
        let device = 0x10 + self.packages.len() as u8;
        let some = |numbers: &mut Numbers, n: usize| (n > 0).then(|| numbers.below(n));
        match self.numbers.below(12) {
            // A new device.
            0..=3 => self.add(Package::honest(device)),
            // A replaced device, or one of another device's keys: the package it is taken from may be
            // queued, withdrawn, in the tree or gone from it.
            4..=6 => {
                if let Some(at) = some(&mut self.numbers, self.packages.len()) {
                    let (from, how) = (&self.packages[at], self.numbers.below(4));
                    let mut package = Package::honest(from.device);
                    match how {
                        0 => package.signer = from.signer.clone(),
                        1 => package.encryption = from.encryption.clone(),
                        2 => package.init = from.init.clone(),
                        _ => package.init = from.encryption.clone(),
                    }
                    self.add(package);
                }
            }
            // The same proposal again.
            7 => {
                if let Some(at) = some(&mut self.numbers, self.held.len()) {
                    let message = self.held[at].message.clone();
                    self.hold(message, None);
                }
            }
            // One whose transaction failed goes out of the queue, and sometimes comes back.
            8 => {
                if let Some(at) = some(&mut self.numbers, self.held.len()) {
                    let (message, kp) = (self.held[at].message.clone(), self.held[at].kp.clone());
                    self.unqueue(at);
                    if self.numbers.below(2) == 0 {
                        self.agree();
                        self.hold(message, kp);
                    }
                }
            }
            // The Remove of a member, and an Add of it under the key it has.
            9 => {
                let members = self.room.ds.members();
                let member = &members[self.numbers.below(members.len())];
                if member.leaf_index != 0 {
                    let remove = external_propose_remove(
                        LeafNodeIndex::new(member.leaf_index),
                        self.room.group_id.clone(),
                        GroupEpoch::from(self.room.ds.epoch()),
                        &self.room.instance,
                    )
                    .expect("external Remove");
                    self.hold(remove, None);
                    let key = member.signature_key;
                    if let Some(from) = self.packages.iter().find(|p| p.signer.public() == key) {
                        let mut package = Package::honest(from.device);
                        package.signer = from.signer.clone();
                        self.add(package);
                    }
                }
            }
            10 => {
                let state = self.room.ds.export_state();
                self.load_again(&state);
            }
            _ => {
                let lands = self.numbers.below(2) == 0;
                self.commit(lands);
            }
        }
    }

    fn verdicts(
        &self,
        ds: &DillaPublicGroup,
        against_queue: bool,
        references: &[&[u8]],
    ) -> Vec<QueueVerdict> {
        let judged: Vec<QueuedRef<'_>> = references
            .iter()
            .map(|reference| QueuedRef {
                reference,
                rehearsed: true,
            })
            .collect();
        ds.judge_queue(against_queue, &judged).expect("judge_queue")
    }

    /// Asks about each proposal alone, then about all, against the queue and without it: the handle that
    /// has kept keys, one that has just been loaded, and the keys counted anew say the same.
    fn agree(&mut self) {
        let fresh = || {
            DillaPublicGroup::import_state(&self.room.ds.export_state(), &self.room.group_id)
                .expect("import_state")
        };
        let missing: &[u8] = &[7; 32];
        for against_queue in [true, false] {
            let mut counted = CountedAnew::of(&self.room.ds);
            if against_queue {
                for kp in self.held.iter().filter_map(|h| h.kp.as_ref()) {
                    counted.package(kp);
                }
            }
            let own = usize::from(against_queue);
            for held in &self.held {
                let asked = [held.reference.as_slice(), missing];
                let kept = self.verdicts(&self.room.ds, against_queue, &asked);
                assert_eq!(kept, self.verdicts(&fresh(), against_queue, &asked));
                let fits = held.kp.as_ref().is_none_or(|kp| counted.fits(kp, own));
                assert_eq!(kept[0] == QueueVerdict::Fits, fits, "{:?}", kept[0]);
                assert_eq!(kept[1], QueueVerdict::Missing);
                self.refused += usize::from(!fits);
            }
            let all: Vec<&[u8]> = self.held.iter().map(|h| h.reference.as_slice()).collect();
            assert_eq!(
                self.verdicts(&self.room.ds, against_queue, &all),
                self.verdicts(&fresh(), against_queue, &all)
            );
        }
    }
}

/// What the judge keeps between two calls changes no answer.
#[test]
fn a_judge_that_has_kept_keys_answers_as_one_that_reads_them_all() {
    let (mut refused, mut merged) = (0, 0);
    for seed in 1..=16 {
        let mut changing = Changing {
            room: room(),
            held: Vec::new(),
            packages: Vec::new(),
            numbers: Numbers(seed * 0x9e37_79b9),
            refused: 0,
            merged: 0,
        };
        for _ in 0..40 {
            changing.step();
            if changing.numbers.below(3) > 0 {
                changing.agree();
            }
        }
        refused += changing.refused;
        merged += changing.merged;
    }
    assert!(refused > 100, "only {refused} refusals were compared");
    assert!(merged > 20, "only {merged} merges were compared");
}

impl Room {
    fn alices_key(&self) -> Vec<u8> {
        encryption_key(self.ds.leaf(LeafNodeIndex::new(0)).expect("Alice's leaf"))
    }

    /// A commit of Alice's that rotates her leaf, staged at the instance. She drops it herself.
    fn staged(&mut self) -> Box<StagedCommit> {
        let bundle = self
            .alice
            .self_update(&self.alice_p, &self.alice_signer)
            .expect("self_update");
        self.alice
            .clear_pending_commit(&self.alice_p)
            .expect("clear");
        match self
            .ds
            .process_message(&RustCrypto::default(), protocol(&bundle.commit))
        {
            Ok(PublicProcessed::StagedCommit { staged, .. }) => staged,
            other => panic!("the instance does not take the commit: {other:?}"),
        }
    }

    /// Whether a new device's Add fits that has `key`.
    fn fits_with(&mut self, key: &[u8]) -> bool {
        let mut package = Package::honest(0xc1);
        package.encryption = key.to_vec();
        let add = self.add(&package);
        let fits = self.judge(core::slice::from_ref(&add)) == [QueueVerdict::Fits];
        let queued = self.ds.queued_proposals().expect("queued_proposals");
        for (reference, _) in queued {
            self.ds.remove_proposal(&reference).expect("remove");
        }
        fits
    }
}

/// The keys of the tree that count are those of the tree the handle has now.
#[test]
fn the_same_epoch_with_another_tree_is_read_again() {
    let mut room = room();
    let (first, second) = (room.staged(), room.staged());
    room.ds.merge_commit(*first).expect("merge");
    let (epoch, first_key) = (room.ds.epoch(), room.alices_key());
    assert!(!room.fits_with(&first_key));
    room.ds.merge_commit(*second).expect("merge");
    assert_eq!(room.ds.epoch(), epoch);
    let second_key = room.alices_key();
    assert_ne!(first_key, second_key);
    assert!(!room.fits_with(&second_key));
    assert!(room.fits_with(&first_key));
}

#[test]
fn a_commit_that_is_staged_and_dropped_changes_no_answer() {
    let mut room = room();
    let key = room.alices_key();
    assert!(!room.fits_with(&key));
    let staged = room.staged();
    let new_key = encryption_key(staged.update_path_leaf_node().expect("a path"));
    assert!(!room.fits_with(&key));
    assert!(room.fits_with(&new_key));
    drop(staged);
    assert!(!room.fits_with(&key));
    assert!(room.fits_with(&new_key));
}

/// Every Add is judged when it is queued, against all that are queued before it. That takes one decoding
/// for each, so twice the Adds are twice the decodings, and the tree is read once in the epoch.
#[cfg(feature = "test-hooks")]
#[test]
fn an_add_is_decoded_once_however_many_are_queued() {
    for adds in [256, 512] {
        let mut room = room();
        for n in 0..adds {
            let add = room.add(&Package::honest(n as u8));
            let reference = room.queue(&add);
            let judged = [QueuedRef {
                reference: &reference,
                rehearsed: true,
            }];
            assert_eq!(
                room.ds.judge_queue(true, &judged).expect("judge_queue"),
                [QueueVerdict::Fits]
            );
        }
        assert_eq!(room.ds.judge_decodes(), adds);
        assert_eq!(room.ds.judge_trees_read(), 1);
    }
}
