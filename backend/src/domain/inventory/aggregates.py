from dataclasses import dataclass, field
from decimal import Decimal

@dataclass
class InventoryItemAggregate:
    quantity: int = 0
    fifo_layers: list[tuple[int, Decimal]] = field(default_factory=list)

    def receive(self, quantity: int, unit_cost: Decimal) -> None:
        if quantity <= 0:
            raise ValueError("Received quantity must be positive")
        if unit_cost < 0:
            raise ValueError("Unit cost cannot be negative")
        self.quantity += quantity
        self.fifo_layers.append((quantity, unit_cost))

    def issue(self, quantity: int) -> Decimal:
        if quantity <= 0:
            raise ValueError("Issued quantity must be positive")
        if quantity > self.quantity:
            raise ValueError("Insufficient inventory")

        remaining = quantity
        total_cost = Decimal("0")
        new_layers: list[tuple[int, Decimal]] = []
        for layer_qty, layer_cost in self.fifo_layers:
            if remaining == 0:
                new_layers.append((layer_qty, layer_cost))
                continue
            consumed = min(layer_qty, remaining)
            total_cost += Decimal(consumed) * layer_cost
            left = layer_qty - consumed
            remaining -= consumed
            if left > 0:
                new_layers.append((left, layer_cost))

        self.quantity -= quantity
        self.fifo_layers = new_layers
        return total_cost
