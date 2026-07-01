/**
 * @finops/ui — public entry point.
 *
 * Re-exports every Shadcn-derived primitive (and, in later tasks, the
 * high-density DataTable) as named exports resolvable by the Web_App
 * (Requirement 10.1). Add new primitives here as they are implemented.
 */
export { Button, buttonVariants, type ButtonProps } from "./components/button";
export { DataTable, type DataTableProps } from "./components/data-table";
export { cn } from "./lib/utils";
