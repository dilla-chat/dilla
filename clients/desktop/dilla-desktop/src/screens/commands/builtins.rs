//! The built-in commands that act on another area (builtin.ts): what each does once it may run, after its question
//! (if it asks one, [`super::confirm`]) was answered. [`dilla_client::features::bot::plan_in`] names the command
//! ([`Builtin`]); Tasks 10, 11, 24 and 25 add their commands here, each ending the pending row it was given with
//! [`dilla_client::features::bot::Bot::settle`].
//!
//! Task 10: the message commands, `/reply /edit /delete /pin /unpin /topic` (builtin.ts:42-60, :116-152, :337-376,
//! :414-423). A decision made as the command runs reads the client's live state, not the frame's snapshot: a question
//! may have been open a while.
//!
//! Task 11: the member moderation commands, `/timeout /untimeout /warn /unban` (builtin.ts:168-182, :204-264). Each
//! checks the member (or Ban Members) again as it runs; `/untimeout` asks its question only once the timeout was read.
//!
//! Task 25: the role commands, `/role add|remove` and `/selfrole list|add|remove` (builtin.ts:265-271, :395-413). A
//! role grant or revocation checks the role and the member again as it runs; a self role is picked only from the roles
//! read as the command runs. The server stays the authority on both.
//!
//! Task 24: the navigation, UI-opening and voice commands, `/giphy /invite /search /thread /dm /modlog /join /leave /mute
//! /unmute /deafen /undeafen` (builtin.ts:88-130, :153-162, :272-277, :400-408). Each opens its screen or changes the
//! call and answers its row; `/dm`, `/invite` and `/join` answer when the thing they wait for has ended.
//!
//! Task 30: every run ends as an [`Outcome`], and an uncertain one keeps its request id in the command memory so the same
//! draft sent again is the same request. The commands that write send that id: `/untimeout`, `/warn` and `/selfrole`
//! as their idempotency key; `/reply` refuses to send again what it sent without an answer
//! ([`dilla_client::features::bot::memory::Publications`]); `/timeout` never sends a sent request again, it reads the
//! timeout instead ([`dilla_client::features::bot::memory::TimeoutAttempts`]).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use dilla_client::calls::CallPhase;
use dilla_client::features::bot::memory::{Publications, TimeoutAttempt};
use dilla_client::features::bot::{self, Ask, Attempt, Builtin, GateAction, Outcome, RemovalStep};
use dilla_client::features::moderation::{self, Evidence, Moderation, Removal, RemovalOutcome};
use dilla_client::features::server_admin::{Parent, hex_id};
use dilla_client::features::voice::MicAsk;
use dilla_client::state::bot::{Conversation, ResultStatus};
use dilla_client::state::roles::SelfRole;
use dilla_client::state::{AppState, ChannelId, CommunityId, MessageId, UserId};
use dilla_client::sync::api::ApiError;
use dilla_client::{Client, ClientError};
use gpui::App;
use zeroize::Zeroizing;

use crate::screens::messages::composing::MAX_LEN;
use crate::slots::SlotCx;

/// builtin.ts `waitForVoiceJoin`: how long `/join` waits for the call before its row says the join is still pending.
const JOIN_ANSWER_WAIT: Duration = Duration::from_secs(35);

/// How often `/join` looks at the call and the conversation (builtin.ts:309).
const JOIN_POLL: Duration = Duration::from_millis(50);

/// The row's answer once the join is neither done nor failed (builtin.ts:304; also a join cancelled without a notice).
const JOIN_PENDING: &str = "Voice join is still pending. Check the call before trying again.";

/// The moderation excerpt's budget in UTF-8 bytes (builtin.test.ts:204, the worker's limit).
const EXCERPT_MAX_BYTES: usize = 512;

/// builtin.ts `publish`: the codes for which the post was definitely not sent.
const NOT_SENT: [&str; 7] = [
    "E_BAD_INPUT",
    "E_FORBIDDEN",
    "E_NOT_FOUND",
    "E_ENVELOPE_LIMIT",
    "E_NOT_READY",
    "E_TRAY_NOT_READY",
    "E_OFFLINE",
];

/// builtin.ts:42: a `/reply` whose send was uncertain is not sent again under the same request.
const NO_MESSAGE_ID: &str = "This send attempt has no returned message ID. Check the conversation and outbox before starting another send.";

/// builtin.ts:227: a sent `/timeout` whose expiry is no longer the one it asked for.
const TIMEOUT_DIFFERS: &str = "The current timeout differs from this attempt. It may have expired or another moderator may have changed it. Review the current timeout before starting a new command.";

/// What `on_send` hands on: `run` with the composer's encoding of its text (`Reply`, `Edit`), and for the removal of
/// another person's message its excerpt (shell-model.ts `excerpt` of the body, at most 512 UTF-8 bytes), read from
/// `state`, the conversation the draft was typed in.
pub fn prepared(
    run: Builtin,
    state: &AppState,
    channel: ChannelId,
    encode: &dyn Fn(&str) -> String,
) -> Builtin {
    prepared_in(
        run,
        state,
        Conversation {
            channel,
            thread: None,
        },
        encode,
    )
}

/// [`prepared`] for a draft typed in `conversation`: in a thread the excerpt is read from the thread's replies.
pub fn prepared_in(
    run: Builtin,
    state: &AppState,
    conversation: Conversation,
    encode: &dyn Fn(&str) -> String,
) -> Builtin {
    match run {
        Builtin::Reply { to, text } => Builtin::Reply {
            to,
            text: encode(&text),
        },
        Builtin::Edit { msg, text } => Builtin::Edit {
            msg,
            text: encode(&text),
        },
        Builtin::RemoveOther {
            msg, seq, reason, ..
        } => {
            let body =
                bot::exact_message_in(state, conversation, &msg.hex()).map_or("", |i| &i.body);
            let mut excerpt = crate::screens::threads::excerpt(
                &crate::screens::messages::mentions::hide_spoilers_plain(body, false),
            );
            let mut cut = excerpt.len().min(EXCERPT_MAX_BYTES);
            while !excerpt.is_char_boundary(cut) {
                cut -= 1;
            }
            excerpt.truncate(cut);
            Builtin::RemoveOther {
                msg,
                seq,
                reason,
                excerpt,
            }
        }
        other => other,
    }
}

/// Whether `run` is a `/timeout` whose `request` already went out (builtin.ts:225): it then asks nothing again and reads
/// the timeout as it runs. Another member or length under the same request asks nothing either: it is refused.
pub fn timeout_was_sent(client: &Client, run: &Builtin, request: [u8; 16]) -> bool {
    let Builtin::Timeout {
        community,
        user,
        seconds,
        ..
    } = run
    else {
        return false;
    };
    let memory = client.bot().memory();
    let memory = memory
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    !matches!(
        memory.timeouts.check(request, *community, *user, *seconds),
        Ok(None)
    )
}

/// Runs `run` for the pending private row `row` of `conversation`, as the run `attempt`; the row says how it ended and
/// the command memory learns it ([`bot::Bot::settle`]).
pub fn run(
    run: Builtin,
    row: u64,
    attempt: Attempt,
    conversation: Conversation,
    ctx: &SlotCx,
    window: gpui::WindowId,
    cx: &mut App,
) {
    let Some(client) = ctx.client.clone() else {
        return;
    };
    let channel = conversation.channel;
    let request = attempt.request;
    let bot = client.bot();
    let memory = bot.memory();
    let asked = attempt.clone();
    let finish = move |outcome: Outcome| {
        bot.settle(conversation, row, &attempt, outcome);
    };
    match run {
        Builtin::Reply { to, text } => {
            if text.trim().is_empty() {
                return finish(failed("Message cannot be empty."));
            }
            if text.len() > MAX_LEN {
                return finish(failed("Message exceeds the 4000 byte limit."));
            }
            // builtin.ts:41-42: a send of this request whose answer was uncertain is never sent again.
            let thread = conversation.thread;
            let key = Publications::key(request, channel, thread, Some(to), &text);
            if lock(&memory).publications.contains(&key) {
                return finish(Outcome::Uncertain(NO_MESSAGE_ID.to_owned()));
            }
            // In a thread the reply is one of its replies (builtin.ts:47 `targetThread`).
            let sent = match thread {
                Some(root) => client.threads().reply_in_thread(channel, root, to, text),
                None => client.threads().reply(channel, to, text),
            };
            cx.background_executor()
                .spawn(async move {
                    let answer = sent_answer(
                        sent.await
                            .unwrap_or_else(|_| Err(ClientError::Network("stopped".into()))),
                    );
                    if matches!(answer, Outcome::Uncertain(_)) {
                        lock(&memory).publications.insert(key);
                    }
                    finish(answer);
                })
                .detach();
        }
        Builtin::Edit { msg, text } => {
            if text.len() > MAX_LEN {
                return finish(failed("Message exceeds the 4000 byte limit."));
            }
            let done = client.messages().edit(channel, msg, text);
            settle(done, "Message edited.", finish, cx);
        }
        Builtin::DeleteOwn { msg } => {
            let done = client.messages().delete(channel, msg);
            settle(done, "Message deleted.", finish, cx);
        }
        Builtin::RemoveOther {
            msg,
            seq,
            reason,
            excerpt,
        } => remove_other(
            &client,
            conversation,
            (msg, seq),
            reason,
            excerpt,
            finish,
            cx,
        ),
        Builtin::Pin { msg, on } => {
            let done = client.messages().pin(channel, msg, on);
            let text = if on {
                "Message pinned."
            } else {
                "Message unpinned."
            };
            settle(done, text, finish, cx);
        }
        Builtin::Topic { channel, text } => {
            let reply = client.server_admin().update_channel(
                channel,
                None,
                Some(&text),
                Parent::Keep,
                None,
            );
            cx.background_executor()
                .spawn(async move {
                    finish(match reply.wait().await {
                        Ok(()) => done("Channel topic updated."),
                        Err(e) => bot::mutation_outcome(&ApiError::local(e.status, &e.code, "")),
                    });
                })
                .detach();
        }
        Builtin::Timeout {
            community,
            user,
            name,
            seconds,
        } => {
            if !still_target(&client, community, user) {
                return finish(failed(RANK_CHANGED));
            }
            timeout(
                &client,
                (community, user, name, seconds),
                request,
                finish,
                cx,
            );
        }
        Builtin::Untimeout {
            community,
            user,
            name,
        } => untimeout(
            &client,
            (community, user, name),
            (row, asked),
            conversation,
            window,
            finish,
            cx,
        ),
        Builtin::UntimeoutConfirmed {
            community,
            user,
            name,
        } => {
            if !still_target(&client, community, user) {
                return finish(failed(RANK_CHANGED));
            }
            // builtin.ts:256: the command's request id, so a resend after an uncertain answer is the same request.
            let job = client
                .moderation()
                .run(move |mo| async move { mo.timeout_for(community, user, request, None).await });
            let said = move |()| format!("{name}’s timeout was removed.");
            moderated(job, said, finish, cx);
        }
        Builtin::Warn {
            community,
            user,
            name,
            reason,
        } => {
            let reason = Zeroizing::new(reason);
            if !still_target(&client, community, user) {
                return finish(failed(RANK_CHANGED));
            }
            // builtin.ts:267: the command's request id.
            let job = client
                .moderation()
                .run(move |mo| async move { mo.warn(community, user, request, &reason).await });
            let said = move |receipt| crate::screens::members::warned_text(&receipt, &name);
            moderated(job, said, finish, cx);
        }
        Builtin::Unban {
            community,
            user,
            name,
        } => {
            if !bot::may_unban(&client.state().borrow(), community) {
                return finish(failed("Your permissions or conversation changed."));
            }
            // builtin.ts:177-180: the bans are read again; a ban lifted meanwhile is not lifted twice.
            let job = client.moderation().run(move |mo| async move {
                let bans = mo.load_bans(community).await?;
                if !bans.iter().any(|b| b.user_id == user) {
                    return Ok(false);
                }
                mo.unban(community, user).await.map(|()| true)
            });
            cx.background_executor()
                .spawn(async move {
                    finish(match job.await {
                        Ok(true) => Outcome::Success(format!("{name} was unbanned.")),
                        Ok(false) => failed("That member is no longer banned."),
                        Err(e) => bot::mutation_outcome(&e),
                    });
                })
                .detach();
        }
        Builtin::Role {
            community,
            user,
            role,
            add,
            ..
        } => {
            // builtin.ts:398-401: the role and the member are checked again against the live state (the question may
            // have been open a while), and the row names them as they are now.
            let Some((role, member)) = bot::assignable_role(
                &client.state().borrow(),
                community,
                &user.hex(),
                &hex_id(&role),
                add,
            ) else {
                return finish(failed("Your permissions or role rank changed."));
            };
            let (user, id) = (member.user, role.id);
            let job = client.roles().run(move |r| async move {
                if add {
                    r.grant_role(community, user, id).await
                } else {
                    r.revoke_role(community, user, id).await
                }
            });
            let ok = if add {
                format!("{} added to {}.", role.name, member.name)
            } else {
                format!("{} removed from {}.", role.name, member.name)
            };
            moderated(job, move |()| ok, finish, cx);
        }
        Builtin::SelfRoleList { community } => {
            let job = client
                .roles()
                .run(move |r| async move { r.load_self_roles(community).await });
            cx.background_executor()
                .spawn(async move {
                    finish(match job.await {
                        Ok(rows) => Outcome::Success(self_role_rows(&rows)),
                        Err(e) => bot::mutation_outcome(&e),
                    });
                })
                .detach();
        }
        Builtin::SelfRole {
            community,
            role,
            add,
        } => {
            // builtin.ts `selfRole` (:405-413): the offered roles are read first; only one of them is picked or
            // dropped, and one already in the asked state is not sent again. The pick carries the command's request id
            // (:428).
            let job = client.roles().run(move |r| async move {
                let rows = r.load_self_roles(community).await?;
                let Some(row) = rows.into_iter().find(|row| hex_id(&row.id) == role) else {
                    return Ok(failed("That role is not currently self-assignable."));
                };
                if row.self_selected == add {
                    return Ok(Outcome::Success(if add {
                        format!("You already have {}.", row.name)
                    } else {
                        format!("You do not have {}.", row.name)
                    }));
                }
                r.select_self_role(community, row.id, add, request).await?;
                let verb = if add { "added" } else { "removed" };
                Ok(Outcome::Success(format!("{} {verb}.", row.name)))
            });
            cx.background_executor()
                .spawn(async move {
                    finish(job.await.unwrap_or_else(|e| bot::mutation_outcome(&e)));
                })
                .detach();
        }
        Builtin::Giphy { query } => {
            let community = client
                .state()
                .borrow()
                .channel(channel)
                .map(|c| c.community_id);
            let Some(community) = community else {
                return finish(failed(
                    "GIF search is available only in a community channel.",
                ));
            };
            // CommandHost.tsx:186 lists `/giphy` only where GIFs are on, so a typed one elsewhere is no command at all.
            let on = crate::screens::attachments::ui::gif_on(&client, community, cx);
            if let Err(row) = giphy_gate(on) {
                return finish(row);
            }
            crate::screens::attachments::ui::open_gifs(
                client.clone(),
                window,
                channel,
                community,
                query,
                cx,
            );
            finish(done("GIF search opened."));
        }
        Builtin::Invite { community } => {
            // The row waits for the dialog: its link shows (created), or it closes first (cancelled).
            crate::screens::create::open_invite_then(
                window,
                community,
                Box::new(move |created, _| {
                    finish(if created {
                        done("Invite created and shown privately.")
                    } else {
                        failed("Invite creation cancelled.")
                    });
                }),
                cx,
            );
        }
        Builtin::Search { query } => {
            crate::screens::search::request_open_with(window, query, cx);
            finish(done("Search opened."));
        }
        Builtin::Thread { root } => {
            crate::screens::threads::open_thread(channel, root, ctx, cx);
            finish(done("Thread opened."));
        }
        Builtin::Dm { user } => open_dm(&client, user, channel, window, finish, cx),
        Builtin::Modlog { community } => {
            super::modlog_dialog::open(window, community, conversation, cx);
            finish(done("Moderation history opened."));
        }
        Builtin::Join { channel: target } => join(&client, target, (window, channel), finish, cx),
        Builtin::Leave => {
            crate::screens::voice::leave(window, cx);
            finish(done("Left voice."));
        }
        Builtin::Voice { muted, deafened } => {
            finish(set_voice(&client, |call| {
                voice_steps(call, (muted, deafened))
            }));
        }
        // Muting a deafened device keeps its deafen (`Voice::set_muted`).
        Builtin::MuteUnderDeafen => finish(set_voice(&client, |_| (None, Some(true)))),
    }
}

/// The command memory, locked (a poisoned lock is still the memory: it holds no invariant a panic could break).
fn lock(
    memory: &std::sync::Mutex<bot::memory::CommandMemory>,
) -> std::sync::MutexGuard<'_, bot::memory::CommandMemory> {
    memory
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// builtin.ts `timeout` (:217-243) once its question was answered. A request id that was already sent is never sent
/// again (the endpoint does not deduplicate): the member's timeout is read, and only the expiry this attempt asked for
/// confirms it. Otherwise the attempt is kept as sent, then sent; a definitive refusal takes it away.
fn timeout(
    client: &Rc<Client>,
    (community, user, name, seconds): (CommunityId, UserId, String, u64),
    request: [u8; 16],
    finish: impl FnOnce(Outcome) + Send + 'static,
    cx: &mut App,
) {
    let memory = client.bot().memory();
    let prior = match lock(&memory)
        .timeouts
        .check(request, community, user, seconds)
    {
        Err(why) => return finish(failed(why)),
        Ok(prior) => prior.cloned(),
    };
    let ok = format!("{name} was timed out.");
    if let Some(prior) = prior {
        let job = client
            .moderation()
            .run(move |mo| async move { mo.timeout_of(community, user).await });
        cx.background_executor()
            .spawn(async move {
                finish(match job.await {
                    Ok(Some(expires)) if expires == prior.expires => {
                        lock(&memory).timeouts.settle(request);
                        Outcome::Success(ok)
                    }
                    Ok(_) => Outcome::Uncertain(TIMEOUT_DIFFERS.to_owned()),
                    Err(e) => bot::mutation_outcome(&e),
                });
            })
            .detach();
        return;
    }
    let expires = client.moderation().ends_in(seconds);
    let begun = lock(&memory).timeouts.begin(
        request,
        TimeoutAttempt {
            community,
            user,
            expires,
            seconds,
            settled: false,
        },
    );
    if let Err(why) = begun {
        return finish(failed(why));
    }
    let job = client.moderation().run(move |mo| async move {
        mo.timeout_for(community, user, request, Some(expires))
            .await
    });
    cx.background_executor()
        .spawn(async move {
            let outcome = match job.await {
                Ok(()) => {
                    lock(&memory).timeouts.settle(request);
                    Outcome::Success(ok)
                }
                Err(e) => {
                    let outcome = bot::mutation_outcome(&e);
                    if matches!(outcome, Outcome::Failure(_)) {
                        lock(&memory).timeouts.remove(request);
                    }
                    outcome
                }
            };
            finish(outcome);
        })
        .detach();
}

/// `/giphy` runs only where the community's GIFs are on; elsewhere the row says it is not a command here.
fn giphy_gate(gifs_on: bool) -> Result<(), Outcome> {
    if gifs_on {
        Ok(())
    } else {
        Err(failed(&bot::not_a_command("giphy")))
    }
}

/// A command typed in a fixture window, which has no client: `/modlog` (its dialog draws from the fixture's state) and
/// `/selfrole list` (its answer is the approved roles the fixture's state holds) have something to show without one, and
/// their rows end as a client's would. The others stay pending, as before.
pub fn run_in_fixture(
    run: Builtin,
    row: u64,
    conversation: Conversation,
    state: &AppState,
    window: gpui::WindowId,
    cx: &mut App,
) {
    match run {
        Builtin::Modlog { community } => {
            super::modlog_dialog::open(window, community, conversation, cx);
            super::finish_fixture_row(
                window,
                row,
                ResultStatus::Success,
                "Moderation history opened.".to_owned(),
                cx,
            );
        }
        Builtin::SelfRoleList { community } => {
            let rows = state.roles.self_roles.get(&community);
            super::finish_fixture_row(
                window,
                row,
                ResultStatus::Success,
                self_role_rows(rows.map_or(&[], Vec::as_slice)),
                cx,
            );
        }
        _ => {}
    }
}

/// builtin.ts `dm` (:98-106): opens (or makes) the direct message with `user` and goes there, unless the window moved off
/// `channel`, the conversation the command was typed in, while it was made.
fn open_dm(
    client: &Rc<Client>,
    user: UserId,
    channel: ChannelId,
    window: gpui::WindowId,
    finish: impl FnOnce(Outcome) + Send + 'static,
    cx: &mut App,
) {
    let answer = client.dms().open_dm(user);
    let handle = cx.windows().into_iter().find(|h| h.window_id() == window);
    cx.spawn(async move |cx| {
        let Ok(Ok(dm)) = answer.await else {
            return finish(failed("Could not open that direct message."));
        };
        let current = cx.update(|cx| crate::screens::threads::channel_of(window, cx));
        if current != Some(channel) {
            return finish(failed(
                "The direct message was opened, but navigation was skipped because the conversation changed.",
            ));
        }
        let went = handle.is_some_and(|handle| {
            gpui::AppContext::update_window(cx, handle, |_, window, cx| {
                crate::screens::dms::navigate(crate::screens::dms::Nav::Dm(dm), window, cx);
            })
            .is_ok()
        });
        finish(if went {
            done("Direct message opened.")
        } else {
            failed("The direct message was opened, but navigation was skipped because the conversation changed.")
        });
    })
    .detach();
}

/// A row's way out that is taken once: the first answer ends it, a later one finds it gone.
#[derive(Clone)]
struct OnceRow(Rc<RefCell<Option<RowEnd>>>);

/// What ends a row, given how it ended.
type RowEnd = Box<dyn FnOnce(Outcome)>;

impl OnceRow {
    fn new(finish: impl FnOnce(Outcome) + 'static) -> Self {
        Self(Rc::new(RefCell::new(Some(Box::new(finish)))))
    }

    fn open(&self) -> bool {
        self.0.borrow().is_some()
    }

    fn end(&self, answer: Outcome) {
        if let Some(finish) = self.0.borrow_mut().take() {
            finish(answer);
        }
    }
}

/// builtin.ts `waitForVoiceJoin` (:296-300): what a look at the call decides. The conversation changing comes first (the
/// join goes on, but the row can no longer say how it ended: uncertain), then a call that is joined.
fn join_poll(conversation_moved: bool, joined: bool) -> Option<Outcome> {
    if conversation_moved {
        Some(Outcome::Uncertain(
            "Voice join is still running after this conversation changed.".to_owned(),
        ))
    } else if joined {
        Some(done("Joined voice."))
    } else {
        None
    }
}

/// What a join's own answer says (builtin.ts:301): the notice's key when it has one. A join with no notice (cancelled,
/// or a trust refusal, which the web sets no join notice for either: `joinFailureKey` is `None`) waits out the web's 35
/// seconds, so its row is the pending sentence, which is uncertain.
fn join_answer(answer: Result<(), dilla_client::ClientError>) -> Outcome {
    match answer {
        Ok(()) => done("Joined voice."),
        Err(e) => match crate::screens::voice::join_failure_key(&e) {
            Some(key) => failed(&format!("Could not join voice ({key}).")),
            None => Outcome::Uncertain(JOIN_PENDING.to_owned()),
        },
    }
}

/// builtin.ts `join` and `waitForVoiceJoin` (:128-130, :294-307): joins `target` and answers once the call is joined, the
/// join failed (with the notice's key), the conversation changed, or [`JOIN_ANSWER_WAIT`] passed. A call already in
/// `target` is joined; one still on its way in is waited for, not started again.
fn join(
    client: &Rc<Client>,
    target: ChannelId,
    (window, channel): (gpui::WindowId, ChannelId),
    finish: impl FnOnce(Outcome) + Send + 'static,
    cx: &mut App,
) {
    let (joined, joining) = {
        let state = client.state();
        let state = state.borrow();
        let here = state.voice.call.channel == Some(target);
        (
            here && state.voice.phase() == CallPhase::In,
            here && state.voice.in_call(),
        )
    };
    if joined {
        return finish(join_poll(false, true).expect("joined"));
    }
    let row = OnceRow::new(finish);
    if !joining {
        let on_join = row.clone();
        crate::screens::voice::join_then(
            target,
            window,
            Box::new(move |answer, _| on_join.end(join_answer(answer))),
            cx,
        );
    }
    // The web looks every 50 ms (a join that ends in the call state, a conversation that changed) and stops at 35 s.
    let client = Rc::downgrade(client);
    cx.spawn(async move |cx| {
        let mut waited = Duration::ZERO;
        while row.open() && waited < JOIN_ANSWER_WAIT {
            let look = cx.update(|cx| {
                let joined = client.upgrade().is_some_and(|c| {
                    let state = c.state();
                    let state = state.borrow();
                    state.voice.call.channel == Some(target) && state.voice.phase() == CallPhase::In
                });
                let moved = crate::screens::threads::channel_of(window, cx) != Some(channel);
                join_poll(moved, joined)
            });
            if let Some(answer) = look {
                row.end(answer);
                return;
            }
            cx.background_executor().timer(JOIN_POLL).await;
            waited += JOIN_POLL;
        }
        row.end(Outcome::Uncertain(JOIN_PENDING.to_owned()));
    })
    .detach();
}

/// builtin.ts `setVoice` (:442-450): makes the `(deafen, mute)` calls that `steps` answers for the call's
/// `(self_mute, self_deaf)` ([`voice_steps`]). The deafen is set first, as the web toggles it first, and the mute only
/// where it then differs (a deafened device is muted too, and unmuting one undeafens it: `Voice::set_muted`).
///
/// What differs is told from what was last asked, not from the published state: a `/mute` typed right after an unmute
/// that is not published yet still mutes.
fn set_voice(
    client: &Rc<Client>,
    steps: impl FnOnce((bool, bool)) -> (Option<bool>, Option<bool>),
) -> Outcome {
    let in_call = client.state().borrow().voice.phase() == CallPhase::In;
    if !in_call {
        return failed("Join a voice call first.");
    }
    let voice = client.voice();
    // In a statement of its own: the calls below wait for this borrow to end (`Voice::mic_ask`).
    let ask = *voice.mic_ask().borrow();
    let (deafen, mute) = steps((ask.muted, ask.deafened));
    if let Some(deafened) = deafen {
        voice.set_deafened(deafened);
    }
    if let Some(muted) = mute {
        voice.set_muted(muted);
    }
    done("Voice settings updated.")
}

/// `state` with the mute and the deafen last asked (`ask`) in place of the published ones, which may be behind: what a
/// voice command is read against, so `/undeafen` right after a mute keeps that mute.
pub(super) fn as_asked(state: &Arc<AppState>, ask: MicAsk) -> Arc<AppState> {
    let v = &state.voice;
    if (v.self_mute, v.self_deaf) == (ask.muted, ask.deafened) {
        return state.clone();
    }
    let mut asked = AppState::clone(state);
    asked.voice.self_mute = ask.muted;
    asked.voice.self_deaf = ask.deafened;
    Arc::new(asked)
}

/// The calls `/mute`, `/unmute`, `/deafen` and `/undeafen` make to end as `(muted, deafened)` from the call's
/// `(self_mute, self_deaf)` as last asked (builtin.ts:446-448): the deafen first and only if it differs, then the mute only where the
/// device, now deafened or not, still differs. A deafened device is muted too, so deafening needs no mute call, and
/// unmuting one is the call that undeafens it (`Voice::set_muted`).
fn voice_steps(
    (self_mute, self_deaf): (bool, bool),
    (muted, deafened): (bool, bool),
) -> (Option<bool>, Option<bool>) {
    let deafen = (self_deaf != deafened).then_some(deafened);
    let mute = ((self_mute || deafened) != muted).then_some(muted);
    (deafen, mute)
}

/// builtin.ts `selfrole list` (:267-271): each offered role as `[x] {name}` (held) or `[ ] {name}`, in the order read.
fn self_role_rows(rows: &[SelfRole]) -> String {
    if rows.is_empty() {
        return "No self-assignable roles are available.".to_owned();
    }
    rows.iter()
        .map(|r| format!("{} {}", if r.self_selected { "[x]" } else { "[ ]" }, r.name))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// builtin.ts: a member's moderation re-checked as it runs (`moderationTarget`) fails with this.
const RANK_CHANGED: &str = "Your permissions or the member’s rank changed.";

/// builtin.ts `moderationTarget(context, member.userId, 'timeout')` against the client's live state: this account still
/// holds Moderate Members in `community` and outranks `user`.
fn still_target(client: &Rc<Client>, community: CommunityId, user: UserId) -> bool {
    bot::moderation_target_for(
        &client.state().borrow(),
        community,
        &user.hex(),
        GateAction::Timeout,
    )
    .is_some_and(|t| t.user == user)
}

/// Waits for a moderation `job` and answers what `ok` makes of its result, or the refusal (builtin.ts `mutationError`: a
/// definitive one fails, any other is uncertain). A client that stopped refuses the job (E_STOPPED): the row still ends.
fn moderated<T: 'static>(
    job: impl std::future::Future<Output = Result<T, ApiError>> + Send + 'static,
    ok: impl FnOnce(T) -> String + Send + 'static,
    finish: impl FnOnce(Outcome) + Send + 'static,
    cx: &mut App,
) {
    cx.background_executor()
        .spawn(async move {
            finish(match job.await {
                Ok(done) => Outcome::Success(ok(done)),
                Err(e) => bot::mutation_outcome(&e),
            });
        })
        .detach();
}

/// The question `/untimeout` asks when `name` has a timeout.
pub(super) fn untimeout_ask(name: &str) -> Ask {
    Ask {
        verb: Some("Remove timeout".to_owned()),
        danger: false,
        title: format!("Remove {name}’s timeout?"),
        body: "This restores the member’s ability to send messages.".to_owned(),
    }
}

/// builtin.ts:245-254: `/untimeout` reads the member's timeout first. None: the row says so and nothing is asked; one:
/// the question ([`super::confirm::ask_builtin`]), its run [`Builtin::UntimeoutConfirmed`] on this same pending row and
/// attempt.
fn untimeout(
    client: &Rc<Client>,
    (community, user, name): (CommunityId, UserId, String),
    (row, attempt): (u64, Attempt),
    conversation: Conversation,
    window: gpui::WindowId,
    finish: impl FnOnce(Outcome) + Send + 'static,
    cx: &mut App,
) {
    let job = client
        .moderation()
        .run(move |mo| async move { mo.timeout_of(community, user).await });
    // Weak: a client released while its timeout was read (Forget, sign-out) asks nothing, so its store can close.
    let client = Rc::downgrade(client);
    cx.spawn(async move |cx| {
        let held = job.await;
        // Released meanwhile: nothing is asked, and the row still ends (as a stopped client's does in `settle`).
        let Some(client) = client.upgrade() else {
            return finish(bot::mutation_outcome_of(&ClientError::Network(
                "stopped".into(),
            )));
        };
        let ask = |cx: &mut App| {
            super::confirm::ask_builtin(
                window,
                super::confirm::AskingBuiltin {
                    ask: untimeout_ask(&name),
                    run: Builtin::UntimeoutConfirmed {
                        community,
                        user,
                        name: name.clone(),
                    },
                    row,
                    attempt,
                    conversation,
                    client: Some(client),
                },
                cx,
            );
        };
        match held {
            Ok(Some(_)) => cx.update(ask),
            Ok(None) => finish(failed(&format!("{name} is not timed out."))),
            Err(e) => finish(bot::mutation_outcome(&e)),
        }
    })
    .detach();
}

fn failed(text: &str) -> Outcome {
    Outcome::Failure(text.to_owned())
}

fn done(text: &str) -> Outcome {
    Outcome::Success(text.to_owned())
}

/// Waits for a message fold and answers `ok`, or the refusal (builtin.ts `mutationError`).
fn settle(
    done: tokio::sync::oneshot::Receiver<Result<(), ClientError>>,
    ok: &'static str,
    finish: impl FnOnce(Outcome) + Send + 'static,
    cx: &mut App,
) {
    cx.background_executor()
        .spawn(async move {
            finish(match done.await {
                Ok(Ok(())) => Outcome::Success(ok.to_owned()),
                Ok(Err(e)) => bot::mutation_outcome_of(&e),
                Err(_) => bot::mutation_outcome_of(&ClientError::Network("stopped".into())),
            });
        })
        .detach();
}

/// builtin.ts `publish`: what the row says of a reply's send. A send that definitely did not leave names its code; any
/// other failure may have sent it, and is uncertain.
fn sent_answer(sent: Result<MessageId, ClientError>) -> Outcome {
    match sent {
        Ok(id) => Outcome::Success(format!(
            "Sent. Message {} is in the conversation outbox.",
            id.hex()
        )),
        Err(ClientError::Sync(code)) if NOT_SENT.contains(&code.as_str()) => {
            failed(&format!("Message was not sent ({code})."))
        }
        Err(_) => Outcome::Uncertain(
            "The send result is uncertain and this attempt cannot safely be retried. Check the conversation and outbox \
             before starting another send."
                .to_owned(),
        ),
    }
}

/// builtin.ts `removeOtherMessage` (:337-376): Manage Messages and the rank above the author are checked again against the
/// live state ([`bot::delete_other_refused`]), then the one `remove_message`, then only the steps [`bot::removal_step`] names, on the client's runtime.
fn remove_other(
    client: &Rc<Client>,
    conversation: Conversation,
    (msg, seq): (MessageId, u64),
    reason: String,
    excerpt: String,
    finish: impl FnOnce(Outcome) + Send + 'static,
    cx: &mut App,
) {
    let (reason, excerpt) = (Zeroizing::new(reason), Zeroizing::new(excerpt));
    let channel = conversation.channel;
    let state = client.state().borrow().clone();
    let item = bot::exact_message_in(&state, conversation, &msg.hex());
    if let Some(why) = bot::delete_other_refused(&state, channel, item, &reason) {
        return finish(failed(why));
    }
    let Some(community) = state.channel(channel).map(|c| c.community_id) else {
        return finish(failed(
            "That message cannot be removed in this conversation.",
        ));
    };
    let job = client.moderation().run(move |mo| async move {
        Ok(removal(&mo, community, channel, msg, seq, &reason, &excerpt).await)
    });
    // A client that stopped refuses the job (E_STOPPED): the row still ends, as one whose outcome is unknown.
    cx.background_executor()
        .spawn(async move {
            finish(job.await.unwrap_or_else(|e| bot::removal_outcome(&e)));
        })
        .detach();
}

/// The outcome of a removal that ended in `e`: one the core did not take sent nothing.
fn not_removed(e: &ApiError) -> Outcome {
    crate::screens::messages::actions::too_many_removals(&e.code)
        .map_or_else(|| bot::removal_outcome(e), failed)
}

/// The removal's sequence: one `remove_message`, then each [`RemovalStep`] at most once.
async fn removal(
    mo: &Moderation,
    community: CommunityId,
    channel: ChannelId,
    msg: MessageId,
    seq: u64,
    reason: &str,
    excerpt: &str,
) -> Outcome {
    let mut o = match mo.remove_message(channel, msg, seq, reason, excerpt).await {
        Ok(o) => o,
        Err(e) => return not_removed(&e),
    };
    let (mut resolved, mut evidence_sent) = (false, false);
    loop {
        match bot::removal_step(&o, resolved, evidence_sent) {
            RemovalStep::Resolve(proof) => {
                // manual-removal.ts `resolveManualRemoval`: any failure is an unknown outcome. The evidence goes with
                // the removal's own request id (builtin.ts:362).
                let r = mo.resolve_removal(proof).await.unwrap_or(RemovalOutcome {
                    removal: Removal::Unknown,
                    proof_request_id: proof,
                    evidence_request_id: None,
                    evidence: Evidence::Unknown,
                });
                o = RemovalOutcome {
                    evidence_request_id: o.evidence_request_id,
                    ..r
                };
                resolved = true;
            }
            RemovalStep::SendEvidence(proof) => {
                o.evidence = mo
                    .send_removal_evidence(community, proof, reason, excerpt)
                    .await
                    .1;
                evidence_sent = true;
            }
            RemovalStep::Done {
                status,
                text,
                uncertain,
            } => return removal_done(status, text, uncertain),
            RemovalStep::Refused(why) => return removal_refused(why),
        }
    }
}

/// A removal the instance refused, in the words of the removal's dialog: nothing was removed.
fn removal_refused(why: moderation::Refusal) -> Outcome {
    failed(crate::strings::t(why.key()))
}

/// A removal's last step as the run's [`Outcome`]: the web's `result('uncertain', …)` lines are uncertain.
fn removal_done(status: ResultStatus, text: String, uncertain: bool) -> Outcome {
    match (uncertain, status) {
        (true, _) => Outcome::Uncertain(text),
        (false, ResultStatus::Success) => Outcome::Success(text),
        (false, _) => Outcome::Failure(text),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use dilla_client::state::{
        ChannelGroupState, Timeline, TimelineItem, TimelineItemState, UserId,
    };

    /// A 33rd removal without an answer to any of the 32 before it is a failure, not an uncertain result.
    #[test]
    fn a_removal_the_core_did_not_take_failed() {
        let full = ApiError::local(0, "E_CORE_LIMIT", "");
        let said = crate::strings::t("mod.error.waiting").to_owned();
        assert_eq!(not_removed(&full), Outcome::Failure(said));
        let lost = ApiError::local(0, "E_NETWORK", "");
        assert_eq!(not_removed(&lost), bot::removal_outcome(&lost));
    }

    /// Review M5: Remove timeout's confirm names its verb, as Delete, Timeout and Remove do; its tone stays the accent.
    #[test]
    fn the_remove_timeout_confirm_names_its_verb() {
        let ask = untimeout_ask("bea");
        assert_eq!(ask.verb.as_deref(), Some("Remove timeout"));
        assert!(!ask.danger);
        assert_eq!(ask.title, "Remove bea’s timeout?");
    }

    /// A DM channel (no community) holding this account's message `[0xa; 16]` with `body`, and the state reading it.
    pub(in crate::screens::commands) fn dm_with(body: &str) -> (AppState, ChannelId, MessageId) {
        let (dm, msg, me) = (ChannelId([5; 16]), MessageId([0xa; 16]), UserId([4; 16]));
        let mut s = AppState::default();
        s.account.user_id = Some(me);
        s.timelines.insert(
            dm,
            Timeline {
                channel_id: dm,
                group: ChannelGroupState::Active,
                items: vec![TimelineItem {
                    provenance: Default::default(),
                    previews: Vec::new(),
                    key: "s1".into(),
                    state: TimelineItemState::Ok,
                    reason: String::new(),
                    sender_user: Some(me),
                    sender_device: None,
                    own: true,
                    bot: false,
                    ts: 0,
                    body: body.into(),
                    msg_id: Some(msg),
                    seq: Some(1),
                    edited: false,
                    reply: None,
                    reactions: Vec::new(),
                    pinned: false,
                    attachments: Vec::new(),
                    mention: false,
                    actions: Vec::new(),
                }],
                has_earlier: false,
            },
        );
        (s, dm, msg)
    }

    /// builtin.ts `publish` and `edit` send `context.encodeMessage(text)`; `removeOtherMessage` sends `excerpt(item.body)`
    /// (line breaks as spaces, 120 characters) within the worker's 512 bytes.
    #[test]
    fn a_command_carries_the_encoded_text_and_the_excerpt() {
        let encode = |t: &str| format!("<{t}>");
        let (s, dm, msg) = dm_with("first line\nsecond line");
        assert_eq!(
            prepared(
                Builtin::Reply {
                    to: msg,
                    text: "hi".into()
                },
                &s,
                dm,
                &encode
            ),
            Builtin::Reply {
                to: msg,
                text: "<hi>".into()
            }
        );
        assert_eq!(
            prepared(
                Builtin::Edit {
                    msg,
                    text: "fixed".into()
                },
                &s,
                dm,
                &encode
            ),
            Builtin::Edit {
                msg,
                text: "<fixed>".into()
            }
        );
        let remove = |s: &AppState| match prepared(
            Builtin::RemoveOther {
                msg,
                seq: 1,
                reason: "spam".into(),
                excerpt: String::new(),
            },
            s,
            dm,
            &encode,
        ) {
            Builtin::RemoveOther {
                reason, excerpt, ..
            } => (reason, excerpt),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            remove(&s),
            ("spam".to_owned(), "first line second line".to_owned()),
            "the reason is not encoded"
        );
        let (long, ..) = dm_with(&"🦀".repeat(300));
        let (_, excerpt) = remove(&long);
        assert_eq!(excerpt.chars().count(), 120);
        assert!(excerpt.len() <= EXCERPT_MAX_BYTES);
    }

    /// CommandHost.tsx:186: `/giphy` is no command where GIFs are off, so a typed one answers as an unknown command does.
    #[test]
    fn a_typed_giphy_is_refused_where_gifs_are_off() {
        assert_eq!(giphy_gate(true), Ok(()));
        assert_eq!(
            giphy_gate(false),
            Err(failed(
                "/giphy isn’t a command here. To post it as text, start with //."
            ))
        );
    }

    /// builtin.ts `setVoice` (:442-450): the deafen goes first and only if it differs; the mute only where the device
    /// then still differs, counting a deafened device as muted.
    #[test]
    fn the_voice_commands_call_only_what_differs() {
        // (self_mute, self_deaf) -> (muted, deafened): (deafen call, mute call)
        let cases = [
            // /mute, /unmute on a plain device
            ((false, false), (true, false), (None, Some(true))),
            ((true, false), (false, false), (None, Some(false))),
            ((true, false), (true, false), (None, None)),
            // /deafen: muted by it, so no mute call
            ((false, false), (true, true), (Some(true), None)),
            ((true, false), (true, true), (Some(true), None)),
            ((false, true), (true, true), (None, None)),
            // /undeafen keeps the mute it had; one that was not muted needs no mute call
            ((false, true), (false, false), (Some(false), None)),
            ((true, true), (true, false), (Some(false), None)),
            // /unmute while deafened: the one call is the mute's, which undeafens
            ((false, true), (false, true), (None, Some(false))),
        ];
        for (call, want, calls) in cases {
            assert_eq!(voice_steps(call, want), calls, "{call:?} to {want:?}");
        }
    }

    /// The setting a voice command does not name is the one last asked: a mute or a deafen that is not published yet is not
    /// undone by `/undeafen` or `/mute`.
    #[test]
    fn a_voice_command_keeps_what_was_asked_and_is_not_published_yet() {
        let mut s = AppState::default();
        s.voice.call.phase = CallPhase::In;
        let state = Arc::new(s);
        let plan = |ask: MicAsk, draft: &str| {
            let bot::Plan::Builtin {
                run: Builtin::Voice { muted, deafened },
                ..
            } = bot::plan_in(&as_asked(&state, ask), None, None, draft)
            else {
                panic!("{draft} sets the voice");
            };
            voice_steps((ask.muted, ask.deafened), (muted, deafened))
        };
        let muted = MicAsk {
            muted: true,
            ..MicAsk::default()
        };
        let deafened = MicAsk {
            deafened: true,
            ..MicAsk::default()
        };
        assert_eq!(plan(muted, "/undeafen"), (None, None), "the mute is kept");
        assert!(
            matches!(
                bot::plan_in(&as_asked(&state, deafened), None, None, "/mute"),
                bot::Plan::Builtin {
                    run: Builtin::MuteUnderDeafen,
                    ..
                }
            ),
            "the deafen is kept, and the mute is recorded under it"
        );
        assert_eq!(plan(muted, "/unmute"), (None, Some(false)));
        assert_eq!(plan(deafened, "/undeafen"), (Some(false), None));
        assert!(
            Arc::ptr_eq(&state, &as_asked(&state, MicAsk::default())),
            "nothing is copied while the state is up to date"
        );
    }

    /// builtin.ts:296-300: a changed conversation ends the wait before a joined call does; neither leaves it running.
    /// The changed conversation's answer is uncertain (the join goes on).
    #[test]
    fn a_join_poll_names_a_moved_conversation_before_a_joined_call() {
        assert_eq!(join_poll(false, false), None);
        assert_eq!(join_poll(false, true), Some(done("Joined voice.")));
        let moved = Outcome::Uncertain(
            "Voice join is still running after this conversation changed.".to_owned(),
        );
        assert_eq!(join_poll(true, false), Some(moved.clone()));
        assert_eq!(join_poll(true, true), Some(moved));
    }

    /// builtin.ts:301: a refused join names its notice's key; a cancelled one or a trust refusal has none and so waits out
    /// the web's 35 seconds (uncertain); the first answer ends the row and a second finds it gone.
    #[test]
    fn a_join_answers_with_its_notice_key_once() {
        let sync = |code: &str| Err(ClientError::Sync(code.into()));
        assert_eq!(join_answer(Ok(())), done("Joined voice."));
        assert_eq!(
            join_answer(sync("E_CALL_FULL")),
            failed("Could not join voice (voice.full).")
        );
        assert_eq!(
            join_answer(Err(ClientError::Network("x".into()))),
            failed("Could not join voice (voice.failed).")
        );
        for none in ["E_CANCELLED", "E_UMK_CHANGED", "E_DEVICE_REVOKED"] {
            assert_eq!(
                join_answer(sync(none)),
                Outcome::Uncertain(JOIN_PENDING.to_owned()),
                "{none}"
            );
        }
        let seen = Rc::new(RefCell::new(Vec::new()));
        let row = {
            let seen = seen.clone();
            OnceRow::new(move |a| seen.borrow_mut().push(a))
        };
        assert!(row.open());
        row.end(failed("first"));
        row.end(failed("second"));
        assert!(!row.open());
        assert_eq!(*seen.borrow(), [failed("first")]);
    }

    /// A fixture window has no client to ask the Bot: `/selfrole list` ends its pending row with the approved roles its state
    /// holds, or says there are none (what the Bot answers for a community that approves no role).
    #[gpui::test]
    fn a_fixture_ends_selfrole_list_from_its_state(cx: &mut gpui::TestAppContext) {
        use super::super::{FixtureRows, add_fixture_row};
        let community = CommunityId([7; 16]);
        let at = Conversation {
            channel: ChannelId([1; 16]),
            thread: None,
        };
        let (_, vcx) = cx.add_window_view(|_, _| gpui::Empty);
        let window = vcx.update(|window, _| window.window_handle().window_id());
        let mut approved = AppState::default();
        approved.roles.self_roles.insert(
            community,
            vec![SelfRole {
                id: [2; 16],
                name: "Crew".into(),
                position: 1,
                self_selected: false,
            }],
        );
        for (state, want) in [
            (
                AppState::default(),
                "No self-assignable roles are available.",
            ),
            (approved, "[ ] Crew"),
        ] {
            vcx.update(|_, cx| {
                let row = add_fixture_row(
                    window,
                    at,
                    crate::screens::shell::Clock::Local,
                    "Working".into(),
                    cx,
                );
                run_in_fixture(
                    Builtin::SelfRoleList { community },
                    row,
                    at,
                    &state,
                    window,
                    cx,
                );
                let rows = &crate::per_window::get_mut::<FixtureRows>(window, cx).0;
                let ended = rows.iter().find(|(_, r)| r.id == row).map(|(_, r)| r);
                let ended = ended.expect("the row");
                assert_eq!(ended.text, want);
                assert_eq!(ended.status, ResultStatus::Success);
            });
        }
    }

    /// builtin.ts:267-271: the self roles are listed held or not, in the order read, or the row says there are none.
    #[test]
    fn self_roles_are_listed_with_their_check() {
        let row = |n: u8, name: &str, self_selected| SelfRole {
            id: [n; 16],
            name: name.into(),
            position: 1,
            self_selected,
        };
        assert_eq!(
            self_role_rows(&[]),
            "No self-assignable roles are available."
        );
        assert_eq!(
            self_role_rows(&[row(1, "Crew", false), row(2, "Night owls", true)]),
            "[ ] Crew · [x] Night owls"
        );
    }

    /// builtin.ts:52-59: a send that definitely did not leave names its code; any other failure may have sent it
    /// (uncertain).
    #[test]
    fn a_reply_that_may_have_been_sent_is_uncertain() {
        let id = MessageId([1; 16]);
        assert_eq!(
            sent_answer(Ok(id)),
            Outcome::Success(format!(
                "Sent. Message {} is in the conversation outbox.",
                id.hex()
            ))
        );
        assert_eq!(
            sent_answer(Err(ClientError::Sync("E_OFFLINE".into()))),
            failed("Message was not sent (E_OFFLINE).")
        );
        for maybe in [
            ClientError::Sync("E_CONFLICT".into()),
            ClientError::Network("reset".into()),
        ] {
            assert!(
                matches!(
                    sent_answer(Err(maybe)),
                    Outcome::Uncertain(t) if t.starts_with("The send result is uncertain")
                ),
                "uncertain"
            );
        }
    }

    /// Task 30: a removal's `result('uncertain', …)` lines are uncertain; the others keep their status.
    #[test]
    fn a_removal_that_may_have_landed_is_uncertain() {
        assert_eq!(
            removal_done(ResultStatus::Failed, "x".into(), true),
            Outcome::Uncertain("x".into())
        );
        assert_eq!(
            removal_done(ResultStatus::Success, "x".into(), false),
            done("x")
        );
        assert_eq!(
            removal_done(ResultStatus::Failed, "x".into(), false),
            failed("x")
        );
        // The command refuses a rank with the words the instance's own refusal gets.
        assert_eq!(
            removal_refused(moderation::Refusal::NotAllowed),
            failed(bot::DELETE_OTHER_OUTRANKED)
        );
        assert_eq!(
            removal_refused(moderation::Refusal::Gone),
            failed(
                "This message is already gone, or you can no longer see the channel. Nothing was removed."
            )
        );
    }
}
