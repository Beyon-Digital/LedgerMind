"""Legacy golden-corpus capture harness, environment, and named fixtures."""

from .fixtures import FIXTURE_NAMES, TENANTS, apply_fixture
from .manifest import build_manifest, resolve_main_sha, write_manifest

__all__ = [
    "FIXTURE_NAMES",
    "TENANTS",
    "apply_fixture",
    "build_manifest",
    "resolve_main_sha",
    "write_manifest",
]
