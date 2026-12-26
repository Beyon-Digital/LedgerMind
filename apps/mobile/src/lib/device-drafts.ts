//! Expenses and invoices kept on this phone when the server cannot be reached.
//!
//! Nothing here is ever sent by itself: a draft is opened, looked at and saved
//! by the person, on the same form and through the same command as any other. A
//! draft belongs to one workspace and one person. It stays through a session
//! that ends by itself, is not shown to anyone else, and is deleted when the
//! person signs out from Menu.

import AsyncStorage from "@react-native-async-storage/async-storage";
import * as FileSystem from "expo-file-system/legacy";
import { ApiError, type MediaObject } from "@finops/api-client";

import { uuid } from "./attempt-key";
import { readAccessToken } from "./auth";
import type { PickedDocument } from "./documents";
import type { Bought } from "./purchase-facts";

const KEY = "ledgermind.device_drafts";

export interface ExpenseDraft {
  kind: "expense";
  amount: string;
  date: string;
  bankId: string;
  accountId: string;
  vendorId: string;
  memo: string;
  /** Missing from drafts kept before an expense had tax. */
  bought?: Bought;
  receipt: {
    file: PickedDocument;
    media?: MediaObject;
    evidenceId?: string;
  } | null;
  /** The key of a try whose answer was lost: it may have been recorded, so
   * sending the expense again must carry the same key. */
  attempt: { key: string } | null;
}

export interface InvoiceDraft {
  kind: "invoice";
  partyId: string;
  currency: string | null;
  dueDate: string;
  memo: string;
  lines: { description: string; quantity: string; unit_price: string }[];
  /** The key of a try whose answer was lost, as on an expense. */
  attempt?: string | null;
}

export type DraftValues = ExpenseDraft | InvoiceDraft;

export interface DeviceDraft<Values extends DraftValues = DraftValues> {
  id: string;
  tenant: string;
  owner: string;
  saved_at: string;
  values: Values;
}

/** Who is signed in, from the token itself; the same words for everyone whose
 * token does not say. */
function owner(): string {
  try {
    const body = readAccessToken()?.split(".")[1];
    if (!body) return "unknown";
    const json = globalThis.atob(body.replace(/-/g, "+").replace(/_/g, "/"));
    const { sub } = JSON.parse(json) as { sub?: unknown };
    return typeof sub === "string" ? sub : "unknown";
  } catch {
    return "unknown";
  }
}

const listeners = new Set<() => void>();
export function onDeviceDrafts(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Changes run one at a time, so two of them cannot lose one. */
let changes: Promise<unknown> = Promise.resolve();
function inTurn<T>(work: () => Promise<T>): Promise<T> {
  const next = changes.then(work, work);
  changes = next.catch(() => undefined);
  return next;
}

const folder = () => `${FileSystem.documentDirectory ?? ""}drafts/`;

/** iOS moves an app's folder when the app is updated, so only the file's own
 * name is trusted from what was stored. */
function whereItIsNow(draft: DeviceDraft): DeviceDraft {
  const { values } = draft;
  if (values.kind !== "expense" || !values.receipt) return draft;
  const { receipt } = values;
  const uri = `${folder()}${receipt.file.uri.split("/").pop() ?? ""}`;
  return {
    ...draft,
    values: {
      ...values,
      receipt: { ...receipt, file: { ...receipt.file, uri } },
    },
  };
}

async function readAll(): Promise<DeviceDraft[]> {
  const text = await AsyncStorage.getItem(KEY);
  if (!text) return [];
  try {
    const parsed: unknown = JSON.parse(text);
    return Array.isArray(parsed)
      ? (parsed as DeviceDraft[]).map(whereItIsNow)
      : [];
  } catch {
    return [];
  }
}

async function writeAll(drafts: DeviceDraft[]): Promise<void> {
  if (drafts.length === 0) await AsyncStorage.removeItem(KEY);
  else await AsyncStorage.setItem(KEY, JSON.stringify(drafts));
  for (const listener of listeners) listener();
}

/** The camera's file is in a cache the system may empty; a draft's is not. */
async function keepFile(
  id: string,
  file: PickedDocument,
): Promise<PickedDocument> {
  if (file.uri.startsWith(folder())) return file;
  const ending = /\.[a-z0-9]{1,5}$/i.exec(file.name)?.[0] ?? "";
  const to = `${folder()}${id}${ending}`;
  await FileSystem.makeDirectoryAsync(folder(), { intermediates: true });
  await FileSystem.deleteAsync(to, { idempotent: true });
  await FileSystem.copyAsync({ from: file.uri, to });
  return { ...file, uri: to };
}

async function dropFile(draft: DeviceDraft | undefined): Promise<void> {
  const uri =
    draft?.values.kind === "expense" ? draft.values.receipt?.file.uri : null;
  if (uri?.startsWith(folder()))
    await FileSystem.deleteAsync(uri, { idempotent: true }).catch(
      () => undefined,
    );
}

export function listDeviceDrafts(tenant: string): Promise<DeviceDraft[]> {
  const me = owner();
  return inTurn(async () =>
    (await readAll())
      .filter((draft) => draft.tenant === tenant && draft.owner === me)
      .sort((a, b) => b.saved_at.localeCompare(a.saved_at)),
  );
}

/** Keeps a draft, or replaces the one it was opened from; resolves to its id.
 * It throws when the phone could not keep it: the form must not say it did. */
export function keepDeviceDraft(
  tenant: string,
  values: DraftValues,
  existing?: string | null,
): Promise<string> {
  if (!readAccessToken())
    return Promise.reject(new Error("Nobody is signed in."));
  const me = owner();
  return inTurn(async () => {
    const id = existing ?? uuid();
    let kept = values;
    if (values.kind === "expense" && values.receipt)
      kept = {
        ...values,
        receipt: {
          ...values.receipt,
          file: await keepFile(id, values.receipt.file),
        },
      };
    const others = (await readAll()).filter((draft) => draft.id !== id);
    await writeAll([
      ...others,
      {
        id,
        tenant,
        owner: me,
        saved_at: new Date().toISOString(),
        values: kept,
      },
    ]);
    return id;
  });
}

export function removeDeviceDraft(id: string): Promise<void> {
  return inTurn(async () => {
    const drafts = await readAll();
    await dropFile(drafts.find((draft) => draft.id === id));
    await writeAll(drafts.filter((draft) => draft.id !== id));
  });
}

/** How many of this person's drafts are on the phone, in every workspace. */
export async function countDeviceDrafts(): Promise<number> {
  const me = owner();
  return inTurn(
    async () => (await readAll()).filter((draft) => draft.owner === me).length,
  );
}

/** Deletes this person's drafts, in every workspace, with their pictures. */
export function forgetDeviceDrafts(): Promise<void> {
  const me = owner();
  return inTurn(async () => {
    const drafts = await readAll();
    for (const draft of drafts.filter((d) => d.owner === me))
      await dropFile(draft);
    await writeAll(drafts.filter((draft) => draft.owner !== me));
  });
}

/** The server did not answer: not a refusal, which keeping would not fix. */
export function unreachable(error: unknown): boolean {
  if (!error) return false;
  if (error instanceof ApiError)
    return (
      error.kind === "network" || !(error.status < 500 || error.status === 501)
    );
  return error instanceof TypeError;
}
