import { Redirect } from "expo-router";

/** The Money hub is gone (ADR-0014): its cards are on Home. */
export default function Route() {
  return <Redirect href="/home" />;
}
