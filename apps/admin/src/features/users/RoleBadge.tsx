import { Badge } from "@astryxdesign/core/Badge";
import {
  Calculator,
  Crown,
  Handshake,
  Keyboard,
  type LucideIcon,
  SearchCheck,
  ShieldCheck,
  User,
} from "lucide-react";

const ROLE_ICONS: Record<string, LucideIcon> = {
  SYSTEM_ADMIN: ShieldCheck,
  COMPANY_OWNER: Crown,
  OWNER: Crown,
  FINANCE_MANAGER: Calculator,
  DATA_ENTRY: Keyboard,
  EXTERNAL_AUDITOR: SearchCheck,
  CA_PARTNER: Handshake,
};

/** A membership role as written by the server, with a picture of what it does. */
export function RoleBadge({ role }: { role: string }) {
  const Icon = ROLE_ICONS[role.toUpperCase()] ?? User;
  return <Badge variant="neutral" label={role} icon={<Icon aria-hidden="true" size={12} />} />;
}
