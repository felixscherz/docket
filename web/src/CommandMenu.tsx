import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type { AgentCommand } from "./api";

/** The commands matching what is typed: only while the box holds `/` and a name, nothing after it. */
function matching(text: string, commands: AgentCommand[]): AgentCommand[] {
  const m = /^\/(\S*)$/.exec(text);
  if (!m) return [];
  const q = m[1].toLowerCase();
  const starts = commands.filter((c) => c.name.toLowerCase().startsWith(q));
  const contains = commands.filter((c) => !c.name.toLowerCase().startsWith(q) && c.name.toLowerCase().includes(q));
  return [...starts, ...contains];
}

/**
 * `/` at the start of a prompt lists the session's commands, filtered as I type;
 * choosing one inserts `/<name> `. Wrap the textarea and pass `onKeyDown` to it first.
 */
export function useCommandMenu(
  text: string,
  setText: (t: string) => void,
  commands: AgentCommand[],
  placement: "above" | "below",
): { onKeyDown: (e: KeyboardEvent) => boolean; wrap: (box: ReactNode) => ReactNode } {
  const [active, setActive] = useState(0);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const list = dismissed === text ? [] : matching(text, commands);
  const open = list.length > 0;
  const listRef = useRef<HTMLUListElement>(null);

  useEffect(() => setActive(0), [text]);
  useEffect(() => {
    listRef.current?.querySelector(".active")?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const choose = (c: AgentCommand) => setText(`/${c.name} `);

  /** Handles the key when the menu is open; returns whether it did. */
  const onKeyDown = (e: KeyboardEvent) => {
    if (!open) return false;
    const n = list.length;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      setActive((a) => (a + (e.key === "ArrowDown" ? 1 : n - 1)) % n);
    } else if ((e.key === "Enter" && !e.metaKey && !e.ctrlKey) || e.key === "Tab") {
      choose(list[Math.min(active, n - 1)]);
    } else if (e.key === "Escape") {
      setDismissed(text); // and keep the dialog open
    } else {
      return false;
    }
    e.preventDefault();
    e.stopPropagation();
    return true;
  };

  const wrap = (box: ReactNode) => (
    <div className={`cmd-wrap cmd-${placement}`}>
      {box}
      {open && (
        <ul className="cmd-menu" role="listbox" ref={listRef}>
          {list.map((c, i) => (
            <li
              key={c.name}
              role="option"
              aria-selected={i === active}
              className={i === active ? "active" : ""}
              onMouseEnter={() => setActive(i)}
              // Before the textarea loses focus.
              onMouseDown={(e) => {
                e.preventDefault();
                choose(c);
              }}
            >
              <span className="cmd-name mono">/{c.name}</span>
              {c.hint && <span className="cmd-hint mono">{c.hint}</span>}
              {c.description && <span className="cmd-desc">{c.description}</span>}
            </li>
          ))}
        </ul>
      )}
    </div>
  );

  return { onKeyDown, wrap };
}
