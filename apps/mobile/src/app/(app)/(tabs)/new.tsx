import React from "react";
import { Redirect } from "expo-router";

/** `/new` by a direct link opens the same sheet as the bar's "Add". */
export default function NewTab(): React.JSX.Element {
  return <Redirect href={"/create" as never} />;
}
