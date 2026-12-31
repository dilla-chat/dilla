//! What a moderator's dialog said of the moderation log. The removal of a message, that of a file and a warning all hold it the
//! same way, and all send it with the request (`dilla_client::features::moderation`, `logged`).

use dilla_client::state::CommunityId;
use dilla_client::state::bot::BotState;

/// Whether the sentence on the screen says that a moderation log keeps the reason. Only drawing the sentence sets it, so a
/// press sends what the person read, also when a Bot came or went since. Nothing was said: nothing is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogSaid(bool);

impl LogSaid {
    /// For the sentence that is drawn now: whether it promises the log of `community`.
    pub fn say(&mut self, bot: &BotState, community: CommunityId) -> bool {
        self.0 = bot.takes_cases(community);
        self.0
    }

    /// What the person read last.
    pub fn logged(self) -> bool {
        self.0
    }
}
