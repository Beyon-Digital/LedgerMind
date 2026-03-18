from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any


@dataclass
class WhiteLabelConfig:
    """Configuration for white-label / embeddable mode.

    Allows accounting firms and partners to customise the LedgerMind
    branding, theme, and feature set for their clients.
    """
    enabled: bool = False
    brand_name: str = "LedgerMind"
    logo_url: str | None = None
    favicon_url: str | None = None
    primary_color: str = "#16a34a"
    secondary_color: str = "#7c3aed"
    support_email: str = "support@ledgermind.com"
    support_url: str | None = None
    custom_domain: str | None = None
    hide_powered_by: bool = False
    allowed_modules: list[str] = field(default_factory=lambda: [
        "ledger", "invoicing", "payroll", "inventory",
        "reconciliation", "reports", "copilot",
    ])
    custom_css: str | None = None
    embed_mode: bool = False
    embed_allowed_origins: list[str] = field(default_factory=list)

    def is_module_enabled(self, module: str) -> bool:
        """Check if a module is enabled for this white-label configuration."""
        return module in self.allowed_modules

    def get_theme(self) -> dict[str, Any]:
        """Return the theme configuration for the frontend."""
        return {
            "brand_name": self.brand_name,
            "logo_url": self.logo_url,
            "favicon_url": self.favicon_url,
            "primary_color": self.primary_color,
            "secondary_color": self.secondary_color,
            "hide_powered_by": self.hide_powered_by,
            "custom_css": self.custom_css,
        }
