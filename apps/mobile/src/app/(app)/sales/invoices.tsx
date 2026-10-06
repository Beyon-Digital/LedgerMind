import { Redirect } from "expo-router";

/** Legacy sales path — superseded by the UX v2 money-in workspace. */
export default function Route() {
  return <Redirect href="/money/incoming" />;
}
