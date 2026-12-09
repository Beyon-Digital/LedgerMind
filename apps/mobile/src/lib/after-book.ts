import type { UseQueryResult } from "@tanstack/react-query";

/** A read that waits for the book, reporting the book's own wait and failure:
 * while the book is missing the read is switched off, which on its own looks
 * like an empty answer. */
export function afterBook<T>(
  book: UseQueryResult<string | null>,
  query: UseQueryResult<T>,
) {
  return {
    data: query.data,
    isLoading: book.isLoading || query.isLoading,
    isError: book.isError || query.isError,
    error: book.error ?? query.error,
    refetch: () => (book.isError ? book.refetch() : query.refetch()),
  };
}
