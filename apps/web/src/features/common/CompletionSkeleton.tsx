import { Skeleton } from "@finops/ui/primitives";

/**
 * Loading shape of an end-of-flow page: the mark, title, detail and action of a
 * completion hero, then `cards` blocks where the record cards land.
 */
export function CompletionSkeleton({ cards = 2 }: { cards?: number }): React.JSX.Element {
  return (
    <div aria-busy="true" className="flex flex-col items-start gap-4 py-6">
      <Skeleton className="size-12 rounded-full" />
      <div className="flex w-full flex-col gap-2">
        <Skeleton className="h-8 w-1/2" />
        <Skeleton className="h-6 w-1/3" />
      </div>
      <Skeleton className="h-10 w-1/4" />
      {Array.from({ length: cards }, (_, index) => (
        <Skeleton key={index} className="mt-4 h-16 w-full" />
      ))}
    </div>
  );
}
