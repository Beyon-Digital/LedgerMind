const mockWrite = jest.fn();
const mockRead = jest.fn();
jest.mock("@react-native-async-storage/async-storage", () => ({
  setItem: (...args: unknown[]) => mockWrite(...args),
  getItem: (...args: unknown[]) => mockRead(...args),
}));

import {
  readDocumentDraft,
  writeDocumentDraft,
} from "../src/lib/document-drafts";

const deferred = () => {
  let resolve!: () => void;
  const promise = new Promise<void>((done) => {
    resolve = done;
  });
  return { promise, resolve };
};
beforeEach(() => {
  jest.clearAllMocks();
  mockWrite.mockResolvedValue(undefined);
  mockRead.mockResolvedValue(null);
});

it("orders an accepted receipt after an old autosave and makes remount hydration await both", async () => {
  const pending = deferred();
  let stored = "";
  mockWrite
    .mockImplementationOnce(async (_key: string, value: string) => {
      await pending.promise;
      stored = value;
    })
    .mockImplementation(async (_key: string, value: string) => {
      stored = value;
    });
  mockRead.mockImplementation(async () => stored);
  const oldSave = writeDocumentDraft("tenant.a.evidence.1", '{"memo":"draft"}');
  const receipt = writeDocumentDraft(
    "tenant.a.evidence.1",
    '{"header_id":"accepted"}',
  );
  const hydrated = readDocumentDraft("tenant.a.evidence.1");
  await Promise.resolve();
  await Promise.resolve();
  expect(mockWrite).toHaveBeenCalledTimes(1);
  expect(mockRead).not.toHaveBeenCalled();
  pending.resolve();
  await Promise.all([oldSave, receipt]);
  await expect(hydrated).resolves.toBe('{"header_id":"accepted"}');
  expect(mockWrite.mock.calls.map((call) => call[1])).toEqual([
    '{"memo":"draft"}',
    '{"header_id":"accepted"}',
  ]);
});

it("lets independent tenant/evidence keys progress while another key waits", async () => {
  const pending = deferred();
  mockWrite.mockImplementation((key: string) =>
    key === "tenant.a.evidence.1" ? pending.promise : Promise.resolve(),
  );
  const slow = writeDocumentDraft("tenant.a.evidence.1", "{}");
  await writeDocumentDraft("tenant.b.evidence.1", '{"importId":"saved"}');
  expect(mockWrite).toHaveBeenCalledTimes(2);
  pending.resolve();
  await slow;
});

it("reports a failed write and permits a subsequent save and read for the same key", async () => {
  mockWrite.mockRejectedValueOnce(new Error("Storage unavailable"));
  const failed = writeDocumentDraft("tenant.a.evidence.2", "{}");
  const failure = expect(failed).rejects.toThrow("Storage unavailable");
  const saved = writeDocumentDraft(
    "tenant.a.evidence.2",
    '{"importId":"accepted"}',
  );
  await Promise.all([failure, saved]);
  mockRead.mockResolvedValue('{"importId":"accepted"}');
  await expect(readDocumentDraft("tenant.a.evidence.2")).resolves.toBe(
    '{"importId":"accepted"}',
  );
});
