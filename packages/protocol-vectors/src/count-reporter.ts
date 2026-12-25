// A `node --test` reporter for src/run-tests.ts: one line, the test file, for each test that ran.
// Suites, skipped and todo tests are not tests that ran. Neither is the entry named after a file
// itself, which is all node reports for an empty file or one that exited before reporting.
type Event = { type: string; data: { name: string; file?: string; details?: { type?: string }; skip?: unknown; todo?: unknown } };

export default async function* (events: AsyncIterable<Event>) {
  for await (const { type, data } of events) {
    if (type !== 'test:pass' && type !== 'test:fail') continue;
    if (data.details?.type === 'suite' || data.skip !== undefined || data.todo !== undefined || data.name === data.file) continue;
    yield `${data.file}\n`;
  }
}
