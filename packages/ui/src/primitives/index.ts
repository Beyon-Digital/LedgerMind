/**
 * Primitives built to the shared design specification (ADR-0012): Radix
 * behaviour, Tailwind token classes, Lucide icons. They live beside the legacy
 * `@finops/ui` kit and are imported from "@finops/ui/primitives"; a screen
 * switches to them when it is rebuilt. Web only.
 */
export { Button, buttonVariants, type ButtonProps } from "./button";
export {
  Dialog,
  DialogClose,
  DialogContent,
  DialogTrigger,
  type DialogContentProps,
} from "./dialog";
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
export { Badge, EmptyState, InlineError, Skeleton } from "./feedback";
export { Select, type SelectOption, type SelectProps } from "./select";
export { Tabs, TabsContent, TabsList, TabsTrigger } from "./tabs";
