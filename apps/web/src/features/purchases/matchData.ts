//! What the bill and order screens read about matching: a bill's match, the
//! matches that touch an order, and the GRNI tie-out for the book. Everything
//! stays decimal text from the server.

import { useQuery } from "@tanstack/react-query";

import { stale } from "../../lib/query";
import { getStockDefaults, stockKeys } from "../inventory/stockApi";
import {
  getGrniTieOut,
  listBillMatches,
  listMatchLines,
  matchKeys,
  type BillMatchRow,
} from "./matchApi";

/** The match a bill carries (a bill is matched once), or `null`. */
export function useBillMatch(billId: string) {
  return useQuery({
    queryKey: matchKeys.ofBill(billId),
    staleTime: stale.accounts,
    queryFn: async ({ signal }): Promise<BillMatchRow | null> => {
      const page = await listBillMatches({ bill_id: billId, limit: 1 }, { signal });
      return page.items[0] ?? null;
    },
  });
}

/** The matches that touch an order, newest first. */
export function useOrderMatches(poId: string) {
  return useQuery({
    queryKey: matchKeys.ofOrder(poId),
    staleTime: stale.accounts,
    queryFn: async ({ signal }): Promise<BillMatchRow[]> => {
      const page = await listBillMatches({ po_id: poId, limit: 50 }, { signal });
      return page.items;
    },
  });
}

/** The lines of a match, once there is one to read. */
export function useMatchLines(matchId: string | null) {
  return useQuery({
    queryKey: matchKeys.lines(matchId ?? "none"),
    staleTime: stale.accounts,
    enabled: matchId != null,
    queryFn: ({ signal }) => listMatchLines(matchId as string, { signal }),
  });
}

/** The tie-out for the book, which needs the account the workspace keeps goods
 * received not invoiced on. With no such account mapped there is nothing to tie
 * out and `mapped` is false. */
export function useGrniTieOut(bookId: string | null) {
  const defaults = useQuery({
    queryKey: stockKeys.defaults(bookId),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => getStockDefaults(bookId as string, { signal }),
  });
  const account = defaults.data?.accounts.grni ?? null;
  const tieOut = useQuery({
    queryKey: matchKeys.tieOut(bookId, account?.account_number ?? null),
    staleTime: stale.accounts,
    enabled: bookId != null && account != null,
    queryFn: ({ signal }) =>
      getGrniTieOut(bookId as string, (account as { account_number: string }).account_number, {
        signal,
      }),
  });
  return {
    account,
    /** The account setting could not be read. */
    settingsFailed: defaults.isError,
    settingsPending: defaults.isPending && bookId != null,
    mapped: account != null,
    tieOut,
    retry: () => {
      void defaults.refetch();
      void tieOut.refetch();
    },
  };
}
