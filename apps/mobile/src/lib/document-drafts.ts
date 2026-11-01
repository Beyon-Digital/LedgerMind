import AsyncStorage from "@react-native-async-storage/async-storage";

// Keep autosaves and accepted receipts in call order, even across screen
// remounts. Each tenant/evidence key has its own queue.
const writes = new Map<string, Promise<void>>();

export function writeDocumentDraft(key: string, json: string): Promise<void> {
  const write = (writes.get(key) ?? Promise.resolve())
    .catch(() => undefined)
    .then(() => AsyncStorage.setItem(key, json));
  writes.set(key, write);
  const release = () => {
    if (writes.get(key) === write) writes.delete(key);
  };
  void write.then(release, release);
  return write;
}

export async function readDocumentDraft(key: string): Promise<string | null> {
  await writes.get(key);
  return AsyncStorage.getItem(key);
}
