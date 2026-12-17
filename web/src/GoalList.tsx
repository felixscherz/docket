import type { Changes, Goal, Project } from "./api";
import { statusLabel } from "./api";
import type { ProjectGoals } from "./App";

const order = ["needs-you", "incomplete", "closing", "working", "merged", "idle"];

function counts(g: Goal) {
  const open = g.sessions.filter((s) => !s.closed);
  const n = (a: string) => open.filter((s) => s.activity === a).length;
  return {
    waiting: n("waiting"),
    unread: n("unread"),
    working: n("working"),
    stopped: n("interrupted") + n("error"),
    total: open.length,
  };
}

export function GoalList({
  projects,
  selected,
  onSelect,
  onNewGoal,
}: {
  projects: ProjectGoals[];
  selected: { root: string; slug: string } | null;
  onSelect: (root: string, slug: string) => void;
  onNewGoal: (p: Project) => void;
}) {
  if (projects.length === 0) {
    return (
      <div className="muted pad">
        No projects yet. Run <code>dk init</code> in a project folder.
      </div>
    );
  }
  return (
    <nav className="goal-list">
      {projects.map(({ project, goals, error }) => (
        <section key={project.root} className="project">
          <div className="project-head">
            <span className="project-name" title={project.root}>
              {project.name}
            </span>
            <button className="ghost small" onClick={() => onNewGoal(project)} title="Create a goal">
              + Goal
            </button>
          </div>
          {error && <div className="error-text small pad-x">{error}</div>}
          {goals.length === 0 && !error && <div className="muted small pad-x">No goals.</div>}
          {[...goals]
            .sort((a, b) => order.indexOf(a.status) - order.indexOf(b.status))
            .map((g) => {
              const c = counts(g);
              const active = selected?.root === project.root && selected.slug === g.slug;
              return (
                <button
                  key={g.slug}
                  className={`goal-item ${active ? "active" : ""}`}
                  onClick={() => onSelect(project.root, g.slug)}
                >
                  <div className="goal-item-top">
                    <span className={`dot status-${g.status}`} />
                    <span className="goal-slug">{g.slug}</span>
                    <span className={`pill status-${g.status}`}>{statusLabel[g.status] ?? g.status}</span>
                  </div>
                  {g.title && g.title !== g.slug && <div className="goal-title">{g.title}</div>}
                  <div className="goal-meta">
                    {c.waiting > 0 && <span className="meta warn">{c.waiting} waiting</span>}
                    {c.stopped > 0 && <span className="meta warn">{c.stopped} stopped</span>}
                    {c.unread > 0 && <span className="meta accent">{c.unread} unread</span>}
                    {c.working > 0 && <span className="meta info">{c.working} working</span>}
                    {c.total === 0 && <span className="meta">no sessions</span>}
                    {g.repos
                      .filter((r) => r.changes && r.changes.files > 0)
                      .map((r) => (
                        <span
                          key={`changes-${r.repo}`}
                          className="meta mono"
                          title={`${r.repo}: ${changesLong(r.changes)} since the base`}
                        >
                          {g.repos.length > 1 ? `${r.repo} ` : ""}+{r.changes!.added} −{r.changes!.removed}
                        </span>
                      ))}
                    {g.repos
                      .filter((r) => r.pr)
                      .map((r) => (
                        <span key={r.repo} className={`meta ci-${r.pr!.ci}`}>
                          #{r.pr!.number} {r.pr!.state === "open" ? ciShort(r.pr!.ci) : r.pr!.state}
                        </span>
                      ))}
                  </div>
                </button>
              );
            })}
        </section>
      ))}
    </nav>
  );
}

export function changesLong(c: Changes | null) {
  if (!c) return "changes unknown: the base branch cannot be resolved";
  if (c.files === 0) return "no changes";
  return `+${c.added} −${c.removed} in ${c.files} file${c.files === 1 ? "" : "s"}`;
}

export function ciShort(ci: string) {
  return { passing: "✓", failing: "✗ CI", pending: "…", none: "" }[ci] ?? ci;
}
