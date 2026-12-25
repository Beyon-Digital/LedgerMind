//! What an expense already held, kept for the bill form it is entered in
//! instead. In memory only: names and amounts stay out of the address.

import type { PickerItem } from "@finops/ui/primitives";

export interface BillStart {
  vendor: PickerItem | null;
  account: PickerItem | null;
  amount: string;
  date: string;
  memo: string;
}

let held: BillStart | null = null;

export function startBillWith(start: BillStart): void {
  held = start;
}
export function heldBill(): BillStart | null {
  return held;
}
export function clearHeldBill(): void {
  held = null;
}
