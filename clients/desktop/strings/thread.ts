// Flow 11 (docs/design/flows/11-slow-mode-announcements-threads.md): threads copy. Keys: thread.*
export const thread = {
  'thread.open': 'reply in thread',
  'thread.summary.one': '1 reply',
  'thread.summary.other': '{count} replies',
  // Task 7 (Signal §5.5): the thread chip's latest reply time, after the count.
  'thread.summary.last': 'last {time}',
  'thread.title': 'Thread',
  'thread.close': 'close thread',
  'thread.composer': 'Reply in thread',
  'thread.noReplies': 'No replies yet.',
  // Task 9 (alpha.30): the header's Threads button lists the channel's threads.
  'thread.list.empty': 'No threads yet',
  'thread.list.emptyHint': 'Reply to a message in a thread and it shows up here.',
  // Ruling T9-d: a list row's accessible name; the second when this device does not know who wrote the root.
  'thread.list.item': '{author}: {excerpt}, {meta}',
  'thread.list.itemNoAuthor': '{excerpt}, {meta}',
  'thread.rootMissing': 'The message that started this thread cannot be shown here.',
} as const;
