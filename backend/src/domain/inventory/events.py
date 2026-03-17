from dataclasses import dataclass

@dataclass(frozen=True)
class InventoryAdjusted:
    item_id: str
    delta: int
