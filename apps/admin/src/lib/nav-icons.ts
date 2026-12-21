import {
  Building2,
  ChartColumn,
  CreditCard,
  Layers,
  LayoutDashboard,
  type LucideIcon,
  ScrollText,
  SlidersHorizontal,
  Sparkles,
  User,
  Users,
} from "lucide-react";

/** The picture for each route, shared by every screen's heading. */
export const ROUTE_ICONS: Record<string, LucideIcon> = {
  overview: LayoutDashboard,
  tenants: Building2,
  tenant: Building2,
  users: Users,
  user: User,
  plans: Layers,
  subscriptions: CreditCard,
  ai: Sparkles,
  "ai-usage": ChartColumn,
  audit: ScrollText,
  settings: SlidersHorizontal,
};
