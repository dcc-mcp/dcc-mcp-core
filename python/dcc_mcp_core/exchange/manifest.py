"""Sidecar ``.dcc-exchange.json`` OpenPBR material and asset handoff manifest."""

from __future__ import annotations

import dataclasses
import json
from pathlib import Path
from typing import Any
from typing import Dict
from typing import List
from typing import Optional
from typing import Tuple
from typing import Union

from dcc_mcp_core.exchange.coordinates import DccCoordinateProfile
from dcc_mcp_core.exchange.coordinates import get_profile

EXCHANGE_SCHEMA_VERSION = "dcc-exchange.v1"

__all__ = [
    "EXCHANGE_SCHEMA_VERSION",
    "ExchangeManifest",
    "MaterialSpec",
    "load_manifest",
    "manifest_path_for",
    "save_manifest",
]


@dataclasses.dataclass
class MaterialSpec:
    """OpenPBR-aligned cross-DCC material specification."""

    name: str
    base_color: Tuple[float, float, float] = (0.8, 0.8, 0.8)
    metallic: float = 0.0
    roughness: float = 0.5
    coat_weight: float = 0.0
    emissive_color: Tuple[float, float, float] = (0.0, 0.0, 0.0)
    emissive_strength: float = 0.0
    wetness: float = 0.0

    def to_dict(self) -> Dict[str, Any]:
        """Serialize this material specification to a JSON-compatible dictionary."""
        return {
            "name": str(self.name),
            "base_color": [float(self.base_color[0]), float(self.base_color[1]), float(self.base_color[2])],
            "metallic": float(self.metallic),
            "roughness": float(self.roughness),
            "coat_weight": float(self.coat_weight),
            "emissive_color": [
                float(self.emissive_color[0]),
                float(self.emissive_color[1]),
                float(self.emissive_color[2]),
            ],
            "emissive_strength": float(self.emissive_strength),
            "wetness": float(self.wetness),
        }

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> MaterialSpec:
        """Deserialize a :class:`MaterialSpec` from a JSON-compatible mapping."""
        bc = data.get("base_color", (0.8, 0.8, 0.8))
        ec = data.get("emissive_color", (0.0, 0.0, 0.0))
        return cls(
            name=str(data["name"]),
            base_color=(float(bc[0]), float(bc[1]), float(bc[2])),
            metallic=float(data.get("metallic", 0.0)),
            roughness=float(data.get("roughness", 0.5)),
            coat_weight=float(data.get("coat_weight", 0.0)),
            emissive_color=(float(ec[0]), float(ec[1]), float(ec[2])),
            emissive_strength=float(data.get("emissive_strength", 0.0)),
            wetness=float(data.get("wetness", 0.0)),
        )


@dataclasses.dataclass
class ExchangeManifest:
    """Sidecar ``.dcc-exchange.json`` manifest traveling alongside FBX/OBJ/ABC/USD assets."""

    source_dcc: str
    asset_path: str
    materials: List[MaterialSpec] = dataclasses.field(default_factory=list)
    frame_range: Tuple[int, int] = (1, 1)
    fps: float = 24.0
    unit_scale_m: Optional[float] = None
    source_profile: Optional[Dict[str, Any]] = None
    schema_version: str = EXCHANGE_SCHEMA_VERSION
    metadata: Dict[str, Any] = dataclasses.field(default_factory=dict)

    def __post_init__(self) -> None:
        prof = get_profile(self.source_dcc)
        self.source_dcc = prof.name
        if self.unit_scale_m is None:
            self.unit_scale_m = prof.unit_scale_m
        if self.source_profile is None:
            self.source_profile = prof.to_dict()
        self.frame_range = (int(self.frame_range[0]), int(self.frame_range[1]))

    def scale_for_target(self, dst_dcc: Union[str, DccCoordinateProfile]) -> float:
        """Compute exact import scale factor when bringing this asset into ``dst_dcc``."""
        dst = get_profile(dst_dcc)
        src_scale = (
            float(self.unit_scale_m) if self.unit_scale_m is not None else get_profile(self.source_dcc).unit_scale_m
        )
        return src_scale / dst.unit_scale_m

    def to_dict(self) -> Dict[str, Any]:
        """Serialize this manifest to a JSON-compatible dictionary."""
        return {
            "schema_version": self.schema_version,
            "source_dcc": self.source_dcc,
            "source_profile": dict(self.source_profile or get_profile(self.source_dcc).to_dict()),
            "unit_scale_m": float(self.unit_scale_m if self.unit_scale_m is not None else 1.0),
            "asset_path": str(self.asset_path),
            "frame_range": [int(self.frame_range[0]), int(self.frame_range[1])],
            "fps": float(self.fps),
            "materials": [m.to_dict() for m in self.materials],
            "metadata": dict(self.metadata),
        }

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> ExchangeManifest:
        """Deserialize an :class:`ExchangeManifest` from a JSON-compatible mapping."""
        fr = data.get("frame_range", [1, 1])
        return cls(
            schema_version=str(data.get("schema_version", EXCHANGE_SCHEMA_VERSION)),
            source_dcc=str(data["source_dcc"]),
            source_profile=dict(data["source_profile"]) if isinstance(data.get("source_profile"), dict) else None,
            unit_scale_m=float(data["unit_scale_m"]) if data.get("unit_scale_m") is not None else None,
            asset_path=str(data["asset_path"]),
            frame_range=(int(fr[0]), int(fr[1])),
            fps=float(data.get("fps", 24.0)),
            materials=[MaterialSpec.from_dict(m) for m in data.get("materials", []) if isinstance(m, dict)],
            metadata=dict(data.get("metadata", {})),
        )


def manifest_path_for(asset_path: Union[str, Path]) -> Path:
    """Return the canonical sidecar path ``<stem>.dcc-exchange.json`` for an asset."""
    p = Path(asset_path)
    return p.with_name(f"{p.stem}.dcc-exchange.json")


def save_manifest(manifest: ExchangeManifest, path: Union[str, Path]) -> Path:
    """Serialize ``manifest`` as formatted UTF-8 JSON to ``path``."""
    out_path = Path(path)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(
        json.dumps(manifest.to_dict(), indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    return out_path


def load_manifest(path: Union[str, Path]) -> ExchangeManifest:
    """Load and validate an :class:`ExchangeManifest` from ``path``."""
    raw = json.loads(Path(path).read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise ValueError(f"Invalid manifest JSON object in {path}")
    return ExchangeManifest.from_dict(raw)
