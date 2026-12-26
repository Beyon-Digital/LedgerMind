/**
 * The app's icon module: import from "@finops/ui/icons", never "lucide-react".
 *
 * It exports Lucide's names with Lucide's props, drawing LedgerMind's own
 * two-tone icon wherever there is one (ADR-0017) and passing Lucide's through
 * otherwise. To draw one more, add its glyph to `@finops/icons` and move its
 * name from the list at the bottom to `own(...)`.
 */
import * as React from "react";
import { ledgerGlyphs, type LedgerGlyphName } from "@finops/icons";
import type { LucideIcon, LucideProps } from "lucide-react";

import { LedgerSvg } from "./components/ledger-svg";

export type { LucideIcon, LucideProps };

/** `lucide` is the class Lucide would have put on the drawing. */
function own(name: LedgerGlyphName, lucide: string): LucideIcon {
  const Component = React.forwardRef<SVGSVGElement, LucideProps>(function Drawn(
    { className, ...props },
    ref,
  ) {
    return (
      <LedgerSvg
        ref={ref}
        glyph={ledgerGlyphs[name]}
        className={[`lucide-${lucide}`, className].filter(Boolean).join(" ")}
        {...props}
      />
    );
  });
  Component.displayName = `Ledger(${lucide})`;
  return Component;
}

export const AlarmClock = own("clock", "alarm-clock");
export const Archive = own("archive", "archive");
export const ArrowLeft = own("back", "arrow-left");
export const ArrowLeftRight = own("arrow", "arrow-left-right");
export const ArrowRight = own("forward", "arrow-right");
export const ArrowUpRight = own("arrow-up-right", "arrow-up-right");
export const BadgePercent = own("tax", "badge-percent");
export const Ban = own("ban", "ban");
export const Banknote = own("payments", "banknote");
export const BanknoteArrowDown = own("money-in", "banknote-arrow-down");
export const BanknoteArrowUp = own("money-out", "banknote-arrow-up");
export const Bell = own("bell", "bell");
export const Book = own("book", "book");
export const BookOpen = own("book", "book-open");
export const BookOpenText = own("accounting", "book-open-text");
export const Boxes = own("inventory", "boxes");
export const Building2 = own("workspace", "building-2");
export const Calendar = own("calendar", "calendar");
export const CalendarCheck = own("calendar", "calendar-check");
export const CalendarClock = own("calendar", "calendar-clock");
export const ChartColumn = own("reports", "chart-column");
export const ChartLine = own("chart", "chart-line");
export const ChartPie = own("chart", "chart-pie");
export const Check = own("check", "check");
export const ChevronDown = own("chevron-down", "chevron-down");
export const ChevronRight = own("chevron", "chevron-right");
export const CircleAlert = own("error", "circle-alert");
export const CircleCheck = own("success", "circle-check");
export const CircleX = own("cancel", "circle-x");
export const ClipboardCheck = own("audit", "clipboard-check");
export const ClipboardList = own("tasks", "clipboard-list");
export const Clock = own("clock", "clock");
export const Copy = own("copy", "copy");
export const CreditCard = own("payments", "credit-card");
export const Download = own("download", "download");
export const Ellipsis = own("more", "ellipsis");
export const Factory = own("assets", "factory");
export const File = own("file", "file");
export const FilePenLine = own("edit", "file-pen-line");
export const FilePlus = own("file-plus", "file-plus");
export const FileText = own("document", "file-text");
export const FileUp = own("upload", "file-up");
export const Files = own("documents", "files");
export const Flame = own("flame", "flame");
export const FolderKanban = own("projects", "folder-kanban");
export const HandCoins = own("expenses", "hand-coins");
export const History = own("history", "history");
export const House = own("home", "house");
export const Image = own("image", "image");
export const Inbox = own("inbox", "inbox");
export const Info = own("info", "info");
export const Landmark = own("bank", "landmark");
export const LayoutGrid = own("menu", "layout-grid");
export const Link = own("link", "link");
export const Link2 = own("link", "link-2");
export const ListChecks = own("tasks", "list-checks");
export const ListFilter = own("filter", "list-filter");
export const LogOut = own("logout", "log-out");
export const Mail = own("mail", "mail");
export const Menu = own("menu", "menu");
export const MessageCircle = own("message", "message-circle");
export const MessageSquare = own("ask", "message-square");
export const Minus = own("minus", "minus");
export const MoreHorizontal = own("more", "more-horizontal");
export const Network = own("group", "network");
export const Package = own("package", "package");
export const PanelLeft = own("menu", "panel-left");
export const Paperclip = own("attachment", "paperclip");
export const Pencil = own("edit", "pencil");
export const PencilLine = own("edit", "pencil-line");
export const Plus = own("plus", "plus");
export const Printer = own("printer", "printer");
export const Receipt = own("receipt", "receipt");
export const ReceiptText = own("receipt", "receipt-text");
export const RefreshCw = own("refresh", "refresh-cw");
export const RotateCcw = own("undo", "rotate-ccw");
export const Search = own("search", "search");
export const Send = own("send", "send");
export const Settings = own("settings", "settings");
export const Settings2 = own("settings", "settings-2");
export const Share2 = own("share", "share-2");
export const Shield = own("shield", "shield");
export const ShieldCheck = own("shield", "shield-check");
export const ShoppingCart = own("procurement", "shopping-cart");
export const Sparkle = own("sparkles", "sparkle");
export const Sparkles = own("sparkles", "sparkles");
export const SquarePen = own("edit", "square-pen");
export const Store = own("vendors", "store");
export const ThumbsDown = own("thumb-down", "thumbs-down");
export const ThumbsUp = own("thumb-up", "thumbs-up");
export const Trash2 = own("trash", "trash-2");
export const TrendingUp = own("trend", "trending-up");
export const TriangleAlert = own("warning", "triangle-alert");
export const Truck = own("truck", "truck");
export const Undo2 = own("undo", "undo-2");
export const Upload = own("upload", "upload");
export const UserPlus = own("user-plus", "user-plus");
export const Users = own("customers", "users");
export const Vault = own("treasury", "vault");
export const Wallet = own("wallet", "wallet");
export const Warehouse = own("workspace", "warehouse");
export const Workflow = own("automation", "workflow");
export const Wrench = own("tool", "wrench");
export const X = own("close", "x");

/* Not drawn yet: Lucide's own. */
export {
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  AtSign,
  Bot,
  Box,
  CalendarPlus,
  Calculator,
  CheckCheck,
  ChevronsUpDown,
  CircleDashed,
  CircleOff,
  CircleSlash,
  CircleStop,
  Coins,
  Eye,
  FileCheck,
  FileMinus,
  FileQuestion,
  FilterX,
  Gauge,
  List,
  ListPlus,
  Loader2,
  LoaderCircle,
  LockOpen,
  PackageCheck,
  PackageOpen,
  PackagePlus,
  PackageX,
  Pause,
  Play,
  PowerOff,
  Quote,
  Square,
  Star,
  Table2,
  UserCheck,
} from "lucide-react";
