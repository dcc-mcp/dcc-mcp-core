"""Advisory disagreement ledger for visual review (issue #2263).

RFC 0005 ranks VLM question-based review second and permits it only as an
advisor measured against the deterministic offline evaluation set.  This
module records every case where an advisory reviewer and a deterministic
verdict disagree, so the disagreement is falsifiable instead of an anecdote.

Only disagreements count, and a reviewer verdict never overrides a hard-gate
rejection.  Pure Python, standard-library only, Python 3.7 safe.
"""

from __future__ import annotations

from dataclasses import dataclass
import hashlib
import json
from typing import Any
from typing import Dict
from typing import Mapping
from typing import Tuple

__all__ = [
    "DISAGREEMENT_LEDGER_SCHEMA_VERSION",
    "REVIEWER_ADVISORY",
    "DisagreementLedger",
    "DisagreementRecord",
    "digest_evidence",
]

DISAGREEMENT_LEDGER_SCHEMA_VERSION = 1
REVIEWER_ADVISORY = "advisory_only"
_ADVISORY_VERDICTS = ("pass", "fail", "unknown")


def _json_safe(value: Any) -> Any:
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    if isinstance(value, Mapping):
        return {str(key): _json_safe(item) for key, item in value.items()}
    if isinstance(value, (list, tuple)):
        return [_json_safe(item) for item in value]
    return str(value)


@dataclass(frozen=True)
class DisagreementRecord:
    """One advisory-vs-deterministic disagreement on a fixed evaluation case."""

    case_id: str
    deterministic_verdict: str
    advisory_verdict: str
    reviewer: str
    evidence_digest: str
    reason: str = ""

    def __post_init__(self) -> None:
        if not self.case_id.strip():
            raise ValueError("case_id must not be blank")
        if self.deterministic_verdict not in _ADVISORY_VERDICTS:
            raise ValueError("deterministic_verdict must be pass, fail, or unknown")
        if self.advisory_verdict not in _ADVISORY_VERDICTS:
            raise ValueError("advisory_verdict must be pass, fail, or unknown")
        if self.deterministic_verdict == self.advisory_verdict:
            raise ValueError("a disagreement requires distinct verdicts")
        if not self.reviewer.strip():
            raise ValueError("reviewer must not be blank")
        if len(self.evidence_digest) != 64 or not all(
            char in "0123456789abcdefABCDEF" for char in self.evidence_digest
        ):
            raise ValueError("evidence_digest must be a 64-character sha256 hex digest")

    def to_dict(self) -> Dict[str, Any]:
        return {
            "case_id": self.case_id,
            "deterministic_verdict": self.deterministic_verdict,
            "advisory_verdict": self.advisory_verdict,
            "reviewer": self.reviewer,
            "evidence_digest": self.evidence_digest,
            "authority": REVIEWER_ADVISORY,
            "reason": self.reason,
        }


def digest_evidence(evidence: Any) -> str:
    """Compute a stable sha256 digest over JSON-serializable review evidence."""
    payload = json.dumps(_json_safe(evidence), ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


@dataclass(frozen=True)
class DisagreementLedger:
    """Ordered, deduplicated ledger of advisory review disagreements."""

    records: Tuple[DisagreementRecord, ...] = ()

    def record(
        self,
        *,
        case_id: str,
        deterministic_verdict: str,
        advisory_verdict: str,
        reviewer: str,
        evidence: Any,
        reason: str = "",
        hard_reject: bool = False,
    ) -> DisagreementLedger:
        """Append a disagreement, or refuse it when a hard gate already rejected.

        A hard-gate failure is authoritative: no advisory verdict may rescue
        it, so attempting to record such a disagreement raises ``ValueError``.
        Agreement is ignored (no noise in the ledger). Duplicate records keyed
        by case, verdicts, reviewer, and evidence digest are idempotent.
        """
        if hard_reject:
            raise ValueError("hard-gate rejections are authoritative and cannot be overruled by advisory review")
        if deterministic_verdict == advisory_verdict:
            return self
        entry = DisagreementRecord(
            case_id=case_id,
            deterministic_verdict=deterministic_verdict,
            advisory_verdict=advisory_verdict,
            reviewer=reviewer,
            evidence_digest=digest_evidence(evidence),
            reason=reason,
        )
        for existing in self.records:
            if (
                existing.case_id == entry.case_id
                and existing.deterministic_verdict == entry.deterministic_verdict
                and existing.advisory_verdict == entry.advisory_verdict
                and existing.reviewer == entry.reviewer
                and existing.evidence_digest == entry.evidence_digest
            ):
                return self
        return DisagreementLedger((*self.records, entry))

    def to_dict(self) -> Dict[str, Any]:
        return {
            "schema_version": DISAGREEMENT_LEDGER_SCHEMA_VERSION,
            "authority": REVIEWER_ADVISORY,
            "records": [record.to_dict() for record in self.records],
        }

    def dumps(self) -> str:
        """Serialize the ledger deterministically."""
        return json.dumps(self.to_dict(), ensure_ascii=False, sort_keys=True, indent=2) + "\n"
