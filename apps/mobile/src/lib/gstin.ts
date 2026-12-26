//! A GSTIN as the server checks one (`tax::gst::valid_gstin`): its shape, its
//! state and its check digit. It says nothing about whether it is registered.

const SHAPE = /^(\d{2})[A-Z]{5}\d{4}[A-Z][1-9A-Z]Z[0-9A-Z]$/;
const DIGITS = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";

/** Capitals and no spaces: the form it is kept in. */
export const tidyGstin = (raw: string): string =>
  raw.replace(/\s/g, "").toUpperCase();

export function validGstin(gstin: string): boolean {
  const state = Number(SHAPE.exec(gstin)?.[1] ?? 0);
  if (!((state >= 1 && state <= 38) || state === 97 || state === 99))
    return false;
  let sum = 0;
  for (let i = 0; i < 14; i++) {
    const product = DIGITS.indexOf(gstin[i]!) * (i % 2 === 0 ? 1 : 2);
    sum += Math.floor(product / 36) + (product % 36);
  }
  return DIGITS[(36 - (sum % 36)) % 36] === gstin[14];
}
