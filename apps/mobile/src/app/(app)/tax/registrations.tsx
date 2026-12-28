import { useLocalSearchParams } from "expo-router";

import { RegistrationsScreen } from "../../../screens/tax/RegistrationsScreen";

export default function Registrations(): React.JSX.Element {
  const { add } = useLocalSearchParams<{ add?: string }>();
  return <RegistrationsScreen adding={add === "1"} />;
}
