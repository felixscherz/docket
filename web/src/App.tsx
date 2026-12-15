import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ApiError, call, subscribe, type Goal, type Project } from "./api";
import { GoalList } from "./GoalList";
import { GoalPanel } from "./GoalPanel";
import { NewGoalDialog } from "./NewGoalDialog";

type Route = { root: string; slug: string; session: string | null } | null;

function parseHash(): Route {
  const parts = window.location.hash.replace(/^#\/?/, "").split("/").map(decodeURIComponent);
  if (parts.length < 2 || !parts[0] || !parts[1]) return null;
  return { root: parts[0], slug: parts[1], session: parts[2] || null };
}

function toHash(r: Route): string {
  if (!r) return "#/";
  const p = [r.root, r.slug, r.session].filter(Boolean).map((x) => encodeURIComponent(x!));
  return "#/" + p.join("/");
}

export type ProjectGoals = { project: Project; goals: Goal[]; error?: string };

export function App() {
  const [projects, setProjects] = useState<ProjectGoals[] | null>(null);
  const [route, setRoute] = useState<Route>(parseHash);
  const [detail, setDetail] = useState<Goal | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [connected, setConnected] = useState(true);
  const [fatal, setFatal] = useState<string | null>(null);
  const [newGoalFor, setNewGoalFor] = useState<Project | null>(null);
  const routeRef = useRef(route);
  routeRef.current = route;

  const navigate = useCallback((r: Route) => {
    window.location.hash = toHash(r);
  }, []);

  useEffect(() => {
    const on = () => setRoute(parseHash());
    window.addEventListener("hashchange", on);
    return () => window.removeEventListener("hashchange", on);
  }, []);

  const loadDetail = useCallback(async (r: Route) => {
    if (!r) {
      setDetail(null);
      return;
    }
    try {
      const d = await call<{ goal?: Goal }>("show", {
        project: r.root,
        target: r.slug,
        mark_seen: false,
      });
      if (routeRef.current?.root === r.root && routeRef.current?.slug === r.slug) {
        setDetail(d.goal ?? null);
        setDetailError(null);
      }
    } catch (e) {
      if (routeRef.current?.slug === r.slug) {
        setDetailError((e as Error).message);
      }
    }
  }, []);

  const loadAll = useCallback(async () => {
    try {
      const { projects } = await call<{ projects: Project[] }>("projects");
      const lists = await Promise.all(
        projects.map(async (project): Promise<ProjectGoals> => {
          try {
            const goals = await call<Goal[]>("ls", { project: project.root });
            return { project, goals };
          } catch (e) {
            return { project, goals: [], error: (e as Error).message };
          }
        }),
      );
      setProjects(lists);
      setFatal(null);
    } catch (e) {
      if (e instanceof ApiError && e.unauthorized) {
        setFatal("Not logged in. Run `dk web` in a terminal to open docket with your login link.");
      } else {
        setFatal((e as Error).message);
      }
    }
    await loadDetail(routeRef.current);
  }, [loadDetail]);

  // Fetch again on every change dk serve reports, at most a few times a second.
  const timer = useRef<number | undefined>(undefined);
  const refresh = useCallback(() => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(loadAll, 200);
  }, [loadAll]);

  useEffect(() => {
    loadAll();
    const stop = subscribe(refresh, setConnected);
    const slow = window.setInterval(refresh, 15000);
    return () => {
      stop();
      window.clearInterval(slow);
    };
  }, [loadAll, refresh]);

  useEffect(() => {
    setDetail(null);
    setDetailError(null);
    loadDetail(route);
  }, [route?.root, route?.slug, loadDetail]); // eslint-disable-line react-hooks/exhaustive-deps

  const project = useMemo(
    () => projects?.find((p) => p.project.root === route?.root)?.project ?? null,
    [projects, route?.root],
  );

  if (fatal && !projects) {
    return (
      <div className="fatal">
        <h1>docket</h1>
        <p>{fatal}</p>
      </div>
    );
  }

  return (
    <div className="app">
      <aside className="sidebar">
        <header className="brand">
          <span className="logo" />
          <span>docket</span>
          {!connected && <span className="offline" title="Reconnecting to dk serve">offline</span>}
        </header>
        {projects === null ? (
          <div className="muted pad">Loading…</div>
        ) : (
          <GoalList
            projects={projects}
            selected={route}
            onSelect={(root, slug) => navigate({ root, slug, session: null })}
            onNewGoal={setNewGoalFor}
          />
        )}
      </aside>
      <main className="main">
        {route && project ? (
          detail ? (
            <GoalPanel
              key={route.root + route.slug}
              project={project}
              goal={detail}
              session={route.session}
              onSelectSession={(id) => navigate({ ...route, session: id })}
              onChanged={refresh}
              onClosedGoal={() => navigate(null)}
            />
          ) : detailError ? (
            <div className="empty">
              <p>{detailError}</p>
            </div>
          ) : (
            <div className="empty muted">Loading…</div>
          )
        ) : (
          <div className="empty">
            <h2>Pick a goal</h2>
            <p className="muted">
              Goals that need you are at the top. Open one to read what its agents said and answer them.
            </p>
          </div>
        )}
      </main>
      {newGoalFor && (
        <NewGoalDialog
          project={newGoalFor}
          onClose={() => setNewGoalFor(null)}
          onCreated={(slug) => {
            setNewGoalFor(null);
            refresh();
            navigate({ root: newGoalFor.root, slug, session: null });
          }}
        />
      )}
    </div>
  );
}
