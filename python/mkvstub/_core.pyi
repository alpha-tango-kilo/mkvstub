"""Type stubs for the native module. Specs are dicts shaped like a TOML spec."""

from typing import Any

class MkvstubError(ValueError):
    """A spec that can't be built."""

class UnsupportedCodecError(MkvstubError):
    """A codec mkvstub recognises but can't build."""

def validate(spec_dict: dict[str, Any], complete: bool) -> None: ...
def build(spec_dict: dict[str, Any]) -> bytes: ...
def to_toml(spec_dict: dict[str, Any]) -> str: ...
def from_toml(text: str) -> dict[str, Any]: ...
