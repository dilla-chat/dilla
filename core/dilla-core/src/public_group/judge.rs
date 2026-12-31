//! Whether the group's members can commit what is queued for them. OpenMLS asks most of this only
//! when a member builds a commit; the delivery service asks it before it hands a proposal out.

use super::state::{DillaPublicGroup, PublicGroupError, openmls};
use crate::mls::{CIPHERSUITE, DILLA_BINDING, context_extensions, leaf_capabilities};
use openmls::ciphersuite::hash_ref::ProposalRef;
use openmls::messages::group_info::VerifiableGroupInfo;
use openmls::prelude::*;
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::OpenMlsRustCrypto;
use std::collections::{BTreeMap, BTreeSet};
use tls_codec::{Deserialize as _, Serialize as _, VLBytes};

/// One queued proposal to judge. `rehearsed` skips the rehearsal of an Add that passed it before: the
/// rehearsal depends on the KeyPackage and the group's fixed context alone.
#[derive(Clone, Copy, Debug)]
pub struct QueuedRef<'a> {
    pub reference: &'a [u8],
    pub rehearsed: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum QueueVerdict {
    /// A member can commit it together with those before it.
    Fits,
    /// No member can. The text names the rule, never a person or a key.
    Refused(&'static str),
    /// None can now, as its KeyPackage's lifetime has ended or not begun by the core's clock.
    OutOfLife,
    /// The queue holds no proposal with that reference, so there is nothing to judge.
    Missing,
}

/// How often each key that a commit needs to be unique occurs. OpenMLS holds an HPKE key against every
/// other: a leaf's, a parent node's and a queued Add's two.
#[derive(Default)]
struct Keys {
    signature: BTreeMap<Vec<u8>, usize>,
    hpke: BTreeMap<Vec<u8>, usize>,
}

impl Keys {
    fn add(&mut self, signature: Vec<u8>, hpke: impl IntoIterator<Item = Vec<u8>>) {
        *self.signature.entry(signature).or_default() += 1;
        for key in hpke {
            *self.hpke.entry(key).or_default() += 1;
        }
    }

    fn add_package(&mut self, keys: &PackageKeys) {
        self.add(
            keys.signature.clone(),
            [keys.encryption.clone(), keys.init.clone()],
        );
    }

    /// Takes back one `add_package` of the same keys.
    fn remove_package(&mut self, keys: &PackageKeys) {
        fn one_less(counts: &mut BTreeMap<Vec<u8>, usize>, key: &[u8]) {
            if let Some(count) = counts.get_mut(key) {
                *count -= 1;
                if *count == 0 {
                    counts.remove(key);
                }
            }
        }
        one_less(&mut self.signature, &keys.signature);
        one_less(&mut self.hpke, &keys.encryption);
        one_less(&mut self.hpke, &keys.init);
    }

    fn signatures(&self, key: &[u8]) -> usize {
        self.signature.get(key).copied().unwrap_or_default()
    }

    fn hpkes(&self, key: &[u8]) -> usize {
        self.hpke.get(key).copied().unwrap_or_default()
    }
}

/// The keys of an Add's KeyPackage.
struct PackageKeys {
    signature: Vec<u8>,
    encryption: Vec<u8>,
    init: Vec<u8>,
}

impl PackageKeys {
    fn of(kp: &KeyPackage) -> Self {
        Self {
            signature: kp.leaf_node().signature_key().as_slice().to_vec(),
            encryption: encryption_key(kp.leaf_node()),
            init: kp.hpke_init_key().as_slice().to_vec(),
        }
    }

    /// Whether the keys occur nowhere else in the tree and the queue. `counted` says that they are in
    /// `queue` once themselves.
    fn fit(&self, tree: &Keys, queue: &Keys, counted: bool) -> Result<(), &'static str> {
        let own = usize::from(counted);
        let hpke_elsewhere = |key: &[u8]| tree.hpkes(key) + queue.hpkes(key) > own;
        if tree.signatures(&self.signature) + queue.signatures(&self.signature) > own {
            return Err("the signature key is in use in the group");
        }
        if self.init == self.encryption || hpke_elsewhere(&self.init) {
            return Err("the init key is in use in the group");
        }
        if hpke_elsewhere(&self.encryption) {
            return Err("the encryption key is in use in the group");
        }
        Ok(())
    }
}

/// The keys that `judge_queue` has read, so that the next call need not decode them again. It decides
/// nothing: every call asks the queue which proposals it holds and the group which tree it has, and what
/// is not known for exactly those is read.
#[derive(Default)]
pub(super) struct KnownKeys {
    /// The keys of the tree with this epoch and tree hash.
    tree: Option<(u64, Vec<u8>, Keys)>,
    /// By reference, which is a hash of the proposal; `None` for one that is not an Add.
    queued: BTreeMap<Vec<u8>, Option<PackageKeys>>,
    /// The count of all keys in `queued`.
    queue: Keys,
    #[cfg(feature = "test-hooks")]
    decoded: usize,
    #[cfg(feature = "test-hooks")]
    trees_read: usize,
}

/// The KeyPackage rules that need no group: suite, version and a leaf that supports what every dilla
/// group requires.
pub(super) fn key_package_serves_dilla(kp: &KeyPackage) -> bool {
    let capabilities = kp.leaf_node().capabilities();
    kp.ciphersuite() == CIPHERSUITE
        && capabilities.versions().contains(&ProtocolVersion::Mls10)
        && capabilities
            .ciphersuites()
            .contains(&VerifiableCiphersuite::from(CIPHERSUITE))
        && capabilities.extensions().contains(&DILLA_BINDING)
        && capabilities.credentials().contains(&CredentialType::Basic)
}

/// A leaf's encryption key, read out of its public encoding, one opaque vector: OpenMLS keeps the slice
/// to itself.
pub(super) fn encryption_key(leaf: &LeafNode) -> Vec<u8> {
    first_vector(leaf.encryption_key())
}

/// A parent node's encryption key, which its encoding (RFC 9420 §7.1) begins with.
fn parent_key(node: &ParentNode) -> Vec<u8> {
    first_vector(node)
}

fn first_vector(value: &impl tls_codec::Serialize) -> Vec<u8> {
    value
        .tls_serialize_detached()
        .and_then(|bytes| VLBytes::tls_deserialize(&mut bytes.as_slice()))
        .map(Into::into)
        .unwrap_or_default()
}

/// The encryption keys of a commit's path above its leaf (RFC 9420 §7.6), read from the framed
/// `PublicMessage` itself: OpenMLS keeps those of a staged public commit to itself. `leaf` is the
/// path's leaf as OpenMLS verified it, and `None` a commit without a path.
fn path_node_keys(
    message: &[u8],
    leaf: Option<&LeafNode>,
) -> Result<Vec<Vec<u8>>, tls_codec::Error> {
    let Some(leaf) = leaf else {
        return Ok(Vec::new());
    };
    let leaf = leaf.tls_serialize_detached()?;
    let malformed = || tls_codec::Error::DecodingError("a commit's path".to_owned());
    let mut rest = message;
    ProtocolVersion::tls_deserialize(&mut rest)?;
    WireFormat::tls_deserialize(&mut rest)?;
    VLBytes::tls_deserialize(&mut rest)?; // group_id
    u64::tls_deserialize(&mut rest)?; // epoch
    Sender::tls_deserialize(&mut rest)?;
    VLBytes::tls_deserialize(&mut rest)?; // authenticated_data
    ContentType::tls_deserialize(&mut rest)?;
    VLBytes::tls_deserialize(&mut rest)?; // proposals
    if u8::tls_deserialize(&mut rest)? != 1 {
        return Err(malformed());
    }
    rest = rest.strip_prefix(leaf.as_slice()).ok_or_else(malformed)?;
    let nodes = VLBytes::tls_deserialize(&mut rest)?;
    let mut nodes = nodes.as_slice();
    let mut keys = Vec::new();
    while !nodes.is_empty() {
        keys.push(VLBytes::tls_deserialize(&mut nodes)?.into());
        VLBytes::tls_deserialize(&mut nodes)?; // encrypted_path_secret
    }
    Ok(keys)
}

/// The questions that `validate_key_package` asks of a published KeyPackage, of one that a commit adds:
/// the leaf supports what every dilla group requires, and others can encrypt to both keys.
pub(super) fn add_is_usable(crypto: &impl OpenMlsCrypto, kp: &KeyPackage) -> bool {
    key_package_serves_dilla(kp)
        && can_encrypt_to(crypto, kp.hpke_init_key().as_slice())
        && can_encrypt_to(crypto, &encryption_key(kp.leaf_node()))
}

/// Whether anybody can encrypt to an HPKE public key: the sealing itself is the test.
pub(super) fn can_encrypt_to(crypto: &impl OpenMlsCrypto, public_key: &[u8]) -> bool {
    crypto
        .hpke_seal(CIPHERSUITE.hpke_config(), public_key, &[], &[], &[])
        .is_ok()
}

impl DillaPublicGroup {
    /// Says of each of `judged` whether a member can commit it with everything else the member holds.
    /// The queue is what the members were handed: an Add that the instance withdrew is still in the
    /// queue of every client that read it, so its keys count until the epoch ends. Of two Adds that
    /// share a key neither fits, so the caller asks before it hands out the second. Without
    /// `against_queue` an Add is held against the tree alone.
    pub fn judge_queue(
        &self,
        against_queue: bool,
        judged: &[QueuedRef<'_>],
    ) -> Result<Vec<QueueVerdict>, PublicGroupError> {
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        let known = &mut *known;
        let (epoch, tree_hash) = (self.epoch(), self.tree_hash());
        let tree = match known.tree.take() {
            Some((e, hash, keys)) if e == epoch && hash == tree_hash => keys,
            _ => {
                #[cfg(feature = "test-hooks")]
                {
                    known.trees_read += 1;
                }
                self.tree_keys()
            }
        };
        let (_, _, tree) = known.tree.insert((epoch, tree_hash, tree));

        let references: BTreeMap<Vec<u8>, ProposalRef> = self
            .store
            .queued_references::<_, ProposalRef>(self.group.group_id())?
            .into_iter()
            .map(|reference| (reference.as_slice().to_vec(), reference))
            .collect();
        let queue = &mut known.queue;
        known.queued.retain(|held, keys| {
            let stays = references.contains_key(held);
            if let (false, Some(keys)) = (stays, keys) {
                queue.remove_package(keys);
            }
            stays
        });
        let mut decoded: BTreeMap<&[u8], QueuedProposal> = BTreeMap::new();
        let asked: BTreeSet<&[u8]> = judged.iter().map(|item| item.reference).collect();
        for (held, reference) in &references {
            if known.queued.contains_key(held) && !asked.contains(held.as_slice()) {
                continue;
            }
            let queued: QueuedProposal = self
                .store
                .queued_proposal(self.group.group_id(), reference)?
                .ok_or(PublicGroupError::StateMissing)?;
            #[cfg(feature = "test-hooks")]
            {
                known.decoded += 1;
            }
            if !known.queued.contains_key(held) {
                let keys = match queued.proposal() {
                    Proposal::Add(add) => Some(PackageKeys::of(add.key_package())),
                    _ => None,
                };
                if let Some(keys) = &keys {
                    known.queue.add_package(keys);
                }
                known.queued.insert(held.clone(), keys);
            }
            decoded.insert(held, queued);
        }

        let nothing = Keys::default();
        let queue = if against_queue {
            &known.queue
        } else {
            &nothing
        };
        judged
            .iter()
            .map(|item| {
                let Some(queued) = decoded.get(item.reference) else {
                    return Ok(QueueVerdict::Missing);
                };
                Ok(match queued.proposal() {
                    Proposal::Add(add) => {
                        let kp = add.key_package();
                        match PackageKeys::of(kp).fit(tree, queue, against_queue) {
                            Ok(()) => self.judge_package(kp, item.rehearsed)?,
                            Err(rule) => QueueVerdict::Refused(rule),
                        }
                    }
                    // A member rotates its leaf by a commit. An Update is optional to a commit, so it
                    // never stands in the way of an Add.
                    Proposal::Update(_) => QueueVerdict::Refused("a member's Update is not taken"),
                    _ => QueueVerdict::Fits,
                })
            })
            .collect()
    }

    /// How many queued proposals `judge_queue` has decoded since the group was loaded.
    #[cfg(feature = "test-hooks")]
    pub fn judge_decodes(&self) -> usize {
        self.known.lock().unwrap_or_else(|e| e.into_inner()).decoded
    }

    /// How often `judge_queue` has read the keys of the whole tree since the group was loaded.
    #[cfg(feature = "test-hooks")]
    pub fn judge_trees_read(&self) -> usize {
        self.known
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .trees_read
    }

    fn tree_keys(&self) -> Keys {
        let mut keys = Keys::default();
        for member in self.group.members() {
            keys.add(member.signature_key, [member.encryption_key]);
        }
        for key in self.parent_keys() {
            *keys.hpke.entry(key).or_default() += 1;
        }
        keys
    }

    fn parent_keys(&self) -> impl Iterator<Item = Vec<u8>> {
        self.group
            .treesync()
            .full_parents()
            .map(|(_, node)| parent_key(node))
    }

    fn judge_package(
        &self,
        kp: &KeyPackage,
        rehearsed: bool,
    ) -> Result<QueueVerdict, PublicGroupError> {
        if kp.life_time().validate().is_err() {
            return Ok(QueueVerdict::OutOfLife);
        }
        if self.group.validate_key_package_for_add(kp).is_err() {
            return Ok(QueueVerdict::Refused(
                "the KeyPackage does not suit the group",
            ));
        }
        if !rehearsed && !self.rehearse_add(kp)? {
            return Ok(QueueVerdict::Refused(
                "a commit cannot be built with the KeyPackage",
            ));
        }
        Ok(QueueVerdict::Fits)
    }

    /// Builds, in a throwaway group of the same context, the commit that adds `kp` and the next one,
    /// whose path is encrypted to the new leaf. It takes no secret of a member, and leaves nothing out
    /// that a member's own commit would ask of the KeyPackage itself.
    fn rehearse_add(&self, kp: &KeyPackage) -> Result<bool, PublicGroupError> {
        let provider = OpenMlsRustCrypto::default();
        let signer = SignatureKeyPair::new(SignatureScheme::ED25519).map_err(openmls)?;
        let config = MlsGroupCreateConfig::builder()
            .ciphersuite(self.group.ciphersuite())
            .capabilities(leaf_capabilities())
            .with_group_context_extensions(self.group.group_context().extensions().clone())
            .build();
        let mut group = MlsGroup::new(
            &provider,
            &signer,
            &config,
            CredentialWithKey {
                credential: BasicCredential::new(Vec::new()).into(),
                signature_key: signer.public().into(),
            },
        )
        .map_err(openmls)?;
        if group
            .add_members(&provider, &signer, core::slice::from_ref(kp))
            .is_err()
        {
            return Ok(false);
        }
        group.merge_pending_commit(&provider).map_err(openmls)?;
        Ok(group
            .self_update(&provider, &signer, LeafNodeParameters::default())
            .is_ok())
    }

    /// How many nodes of the tree, leaves and parents, nobody can encrypt to or share their key with
    /// another. In a tree that an honest group has, none.
    pub fn broken_nodes(&self, crypto: &impl OpenMlsCrypto) -> usize {
        let mut seen = BTreeSet::new();
        self.group
            .members()
            .map(|member| member.encryption_key)
            .chain(self.parent_keys())
            .filter(|key| !can_encrypt_to(crypto, key) || !seen.insert(key.clone()))
            .count()
    }

    /// The two questions for every key that a commit brings into the tree: the others can encrypt to
    /// it, and no other node has it. `message` is the framed commit. OpenMLS has compared the leaves
    /// with each other. A leaf that the commit removes still counts against the path, whose keys are
    /// always new, and not against an Add, whose device may come back with the KeyPackage it had.
    pub(super) fn commit_keys_are_usable(
        &self,
        crypto: &impl OpenMlsCrypto,
        message: &[u8],
        staged: &StagedCommit,
    ) -> Result<bool, PublicGroupError> {
        let leaf = staged.update_path_leaf_node();
        let mut path = path_node_keys(message, leaf).map_err(openmls)?;
        path.extend(leaf.map(encryption_key));
        let parents: BTreeSet<Vec<u8>> = self.parent_keys().collect();
        let mut taken: BTreeSet<Vec<u8>> = parents.clone();
        taken.extend(self.group.members().map(|member| member.encryption_key));
        let path_is_new = path.iter().all(|key| taken.insert(key.clone()));

        let brought: Vec<Vec<u8>> = staged
            .add_proposals()
            .map(|p| encryption_key(p.add_proposal().key_package().leaf_node()))
            .chain(
                staged
                    .update_proposals()
                    .map(|p| encryption_key(p.update_proposal().leaf_node())),
            )
            .collect();
        Ok(path_is_new
            && brought
                .iter()
                .all(|key| !parents.contains(key) && !path.contains(key))
            && path
                .iter()
                .chain(&brought)
                .all(|key| can_encrypt_to(crypto, key))
            && staged
                .add_proposals()
                .all(|p| add_is_usable(crypto, p.add_proposal().key_package())))
    }

    /// Whether a device outside the group can join by `info`, signed for the epoch this group is at:
    /// it describes this group and names `signer`, the key to join by can be encrypted to, and it
    /// brings no tree of its own, which a joiner would take instead of the instance's.
    pub fn group_info_serves(
        &self,
        crypto: &impl OpenMlsCrypto,
        info: &VerifiableGroupInfo,
        signer: u32,
    ) -> Result<bool, PublicGroupError> {
        // RFC 9420 §12.4.3: GroupInfoTBS is the context, the extensions, the confirmation tag and the
        // signer. OpenMLS keeps the last two to itself.
        let mut tail = self
            .group
            .confirmation_tag()
            .tls_serialize_detached()
            .map_err(openmls)?;
        tail.extend(signer.to_be_bytes());
        let mut head = info
            .group_context()
            .tls_serialize_detached()
            .map_err(openmls)?;
        info.extensions()
            .tls_serialize(&mut head)
            .map_err(openmls)?;
        let bytes = info.tls_serialize_detached().map_err(openmls)?;
        Ok(info.group_context() == self.group.group_context()
            && info.extensions().ratchet_tree().is_none()
            && info
                .extensions()
                .external_pub()
                .is_some_and(|e| can_encrypt_to(crypto, e.external_pub().as_slice()))
            && bytes
                .strip_prefix(head.as_slice())
                .is_some_and(|rest| rest.starts_with(&tail)))
    }

    /// Whether the group's suite, version and context extensions are exactly what `DillaGroup::create`
    /// writes for its binding and external senders.
    pub fn context_is_dillas(&self) -> bool {
        let Some(binding) = self.binding() else {
            return false;
        };
        let context = self.group.group_context();
        let senders = context.extensions().external_senders().cloned();
        if senders.is_some() && !binding.kind.has_external_sender() {
            return false;
        }
        self.group.ciphersuite() == CIPHERSUITE
            && self.group.version() == ProtocolVersion::Mls10
            && context_extensions(binding, senders)
                .is_ok_and(|written| written == *context.extensions())
    }
}
