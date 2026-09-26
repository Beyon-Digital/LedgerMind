import { readAccessToken } from "./auth";
import { runtimeConfig } from "./runtime-config";

export interface Account {
  id: string;
  account_number: string;
  account_name: string;
  account_type: string;
  balance: string;
  is_active: boolean;
}

export interface LedgerLine {
  entry_id: string;
  description: string;
  value_date: string;
  debit_amount: string;
  credit_amount: string;
  running_balance: string;
}

async function request<T>(path: string): Promise<T> {
  const token = readAccessToken();
  const response = await fetch(`${runtimeConfig().apiBaseUrl}${path}`, {
    headers: token ? { authorization: `Bearer ${token}` } : {},
  });
  if (!response.ok) throw new Error(`Could not load live data (${response.status}).`);
  return response.json() as Promise<T>;
}

export const accountingApi = {
  accounts: () => request<{ accounts: Account[] }>("/api/v1/accounts"),
  account: (number: string) =>
    request<{ account: Account }>(`/api/v1/accounts/${encodeURIComponent(number)}`),
  ledger: (number: string) =>
    request<{ lines: LedgerLine[] }>(`/api/v1/ledger/${encodeURIComponent(number)}`),
};
