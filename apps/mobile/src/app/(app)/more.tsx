import { Redirect } from "expo-router";

/** The old "More" address now lives in the Menu tab. */
export default function Route() {
  return <Redirect href={"/menu" as never} />;
}
