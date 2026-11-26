import { diffWords } from "diff";

/** Word-level changes from the original to the current text. Additions are
 * underlined, removals struck through - never colour alone. */
export function DiffView({ before, after }: { before: string; after: string }) {
  const parts = diffWords(before, after);
  const changed = parts.some((p) => p.added || p.removed);
  return (
    <>
      <p className="text-body diff">
        {parts.map((p, i) =>
          p.added ? (
            <ins key={i}>{p.value}</ins>
          ) : p.removed ? (
            <del key={i}>{p.value}</del>
          ) : (
            <span key={i}>{p.value}</span>
          ),
        )}
      </p>
      <div className="text-note">
        {changed ? (
          <>
            <ins style={{ textDecorationColor: "var(--success)" }}>added</ins> · <del>removed</del> - only punctuation,
            capitalization and filler words may change.
          </>
        ) : (
          "No changes - the current text matches the original word for word."
        )}
      </div>
    </>
  );
}
