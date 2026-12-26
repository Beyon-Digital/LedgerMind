/**
 * Primitives built to the shared design specification (ADR-0012): Radix
 * behaviour, Tailwind token classes, Lucide icons. They live beside the legacy
 * `@finops/ui` kit and are imported from "@finops/ui/primitives"; a screen
 * switches to them when it is rebuilt. Web only.
 */
export { Button, buttonVariants, type ButtonProps } from "./button";
export { Checkbox, type CheckboxProps } from "./checkbox";
export { Combobox, type ComboboxOption, type ComboboxProps } from "./combobox";
export {
  DatePicker,
  type DateEntryError,
  type DatePickerLabels,
  type DatePickerProps,
} from "./date-picker";
export {
  Dialog,
  DialogClose,
  DialogContent,
  DialogTrigger,
  type DialogContentProps,
} from "./dialog";
export { Disclosure, type DisclosureProps } from "./disclosure";
export { Drawer, DrawerClose, DrawerContent, type DrawerContentProps } from "./drawer";
export { Sheet, SheetContent, SheetTrigger, type SheetContentProps } from "./sheet";
export { FilePicker, type FilePickerProps } from "./file-picker";
export {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  type DropdownMenuContentProps,
  type DropdownMenuItemProps,
} from "./dropdown-menu";
export { EntityPicker, type EntityPickerProps, type PickerItem } from "./entity-picker";
export {
  Field,
  Input,
  Label,
  Textarea,
  type FieldProps,
  type InputProps,
  type TextareaProps,
} from "./field";
export { Badge, CompletionHero, EmptyState, InlineError, Skeleton } from "./feedback";
export { CollapsingRow } from "./collapsing-row";
export {
  ChoiceTiles,
  IconChip,
  IconTile,
  SectionTitle,
  TileGrid,
  type ChoiceOption,
  type IconChipProps,
  type IconTileProps,
} from "./icon-visuals";
export { SuccessMark } from "./success-mark";
export { AreaTile, areaClass } from "./area";
export { Toaster, toast, type ToastAction, type ToastOptions, type ToastTone } from "./toast";
export { useFlash } from "./use-flash";
export {
  Popover,
  PopoverAnchor,
  PopoverClose,
  PopoverContent,
  PopoverTrigger,
  type PopoverContentProps,
} from "./popover";
export {
  Pagination,
  PaginationLoadMore,
  type PaginationLoadMoreProps,
  type PaginationProps,
} from "./pagination";
export { Progress, type ProgressProps } from "./progress";
export { RadioGroup, RadioOption, type RadioOptionProps } from "./radio-group";
export { Select, type SelectOption, type SelectProps } from "./select";
export { Switch, type SwitchProps } from "./switch";
export {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TableSelectCell,
  TableSelectHead,
  useRowSelection,
  type RowSelection,
  type RowSelectionOptions,
  type TableCellProps,
  type TableHeadProps,
  type TableProps,
  type TableRowProps,
  type TableSelectCellProps,
  type TableSelectHeadProps,
  type TableSort,
} from "./table";
export { Tabs, TabsContent, TabsList, TabsTrigger } from "./tabs";
export {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
  type TooltipContentProps,
  type TooltipProps,
  type TooltipProviderProps,
} from "./tooltip";
