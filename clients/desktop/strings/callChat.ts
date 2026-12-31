// The chat of a call (voice room Part 3): the pane beside a voice channel's stage, and its button in the stage's title.
// The words are the design's (docs/design/voice-room-handoff/return-2026-12-25, Spec-Copy); its note names the Bot too.
export const callChat = {
  'callChat.title': 'Chat',
  'callChat.titleNew': 'Chat, {n} new',
  // The button, and read out: an own line that failed while the pane was closed. {title} is one of the two above.
  'callChat.titleUnsent': '{title}, one of your lines may not have been sent',
  'callChat.region': 'call chat',
  'callChat.close': 'close chat',
  // The window got narrow and the pane closed by itself.
  'callChat.closed': 'Chat closed',
  'callChat.note': 'Only people in this call, and the Bot, see this. It is gone when the call ends.',
  'callChat.late': 'Messages sent before you joined are not shown.',
  'callChat.empty': 'No messages in this call yet.',
  'callChat.composer': 'Message the call',
  // Beside the stage of a call this device is not in.
  'callChat.join': 'Join the call to use its chat.',
  'callChat.joinWho': 'Only people in the call see it.',
  'callChat.paused': 'Paused. Nothing is sent.',
  // A line that failed; the second where the server may have taken it all the same.
  'callChat.notSent': 'Not sent.',
  'callChat.unsure': 'This may not have been sent.',
  'callChat.again': 'Send again',
  'callChat.tooLong': 'That is too long for the call’s chat.',
  'callChat.busy': 'Earlier messages are still being sent. Try again in a moment.',
  // A line longer than the pane shows at once.
  'callChat.more': 'Show more',
  'callChat.less': 'Show less',
  // Read out: lines that arrive while the pane is open, and how many came while it was closed or came too fast.
  'callChat.spoken': '{name}: {text}',
  'callChat.arrived': '{n} new in chat',
} as const;
