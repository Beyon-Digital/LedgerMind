from __future__ import annotations

import strawberry


@strawberry.type
class Mutation:
    """Root mutation type.

    Concrete mutations are added in subsequent phases (1.3–1.4 chat mutations,
    1.5 credit system, 1.6 audit mutations, etc.).  A ``ping`` mutation is
    provided here so that the mutation root is always a valid non-empty type.
    """

    @strawberry.mutation
    def ping(self) -> str:
        """Health-check mutation — always returns ``"pong"``."""
        return "pong"
