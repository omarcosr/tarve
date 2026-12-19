// The router example's view: two tabs (people, settings), each with its own stack. Screens stay
// alive while hidden (keep-alive), Settings is a layout with nested routes, its Profile page asks
// before leaving with unsaved changes (an async guard) and Admin redirects unless enabled.
// router.tsx runs it; scripts/smoke-runtime-parity.ts drives it on every runtime.
import { AlertDialog, Button, Card, Column, Row, Switch, Text, TitleBar, Window, component } from "@tarve/core";
import {
  Link, Outlet, TabRouterView, createTabRouter, onActivated, route, useRoute, type NavigationGuard, type Route, type ScreenProps,
} from "@tarve/router";

interface Person { id: string; name: string; role: string }
const people: Person[] = [
  { id: "1", name: "Ada Lovelace", role: "Analyst" },
  { id: "2", name: "Alan Turing", role: "Codebreaker" },
  { id: "3", name: "Grace Hopper", role: "Compiler pioneer" },
];

/** Kept alive: `onActivated` counts how often it shows again without mounting anew. */
const PeopleList = component(() => {
  let returns = 0;
  onActivated(() => returns++);
  return () => (
    <Column gap={10} padding={20}>
      <Text size={20} weight={600}>People</Text>
      {people.map(person => (
        <Link key={person.id} to={`/people/${person.id}`}>{person.name}</Link>
      ))}
      <Link to="/people/42">A person that does not exist</Link>
      <Text size={12} color="#71717a">{`Shown again ${returns} times without remounting.`}</Text>
    </Column>
  );
});

/** Reads the route with useRoute(): no prop drilling for deep components. */
function Breadcrumb() {
  const current = useRoute<Route<"person", { id: string }>>();
  return <Text size={12} color="#71717a">{current.path}</Text>;
}

/**
 * Its likes are local state: keep-alive keeps them while the other tab shows. Next opens another
 * entry of this route, which mounts once at a time: back shows this person afresh.
 */
const Likes = component(() => {
  let likes = 0;
  return () => <Button variant="ghost" onClick={() => likes++}>{`Liked ${likes} times`}</Button>;
});

function PersonScreen({ params, router }: ScreenProps<{ id: string }>) {
  const person = people.find(candidate => candidate.id === params.id);
  const next = people[(people.findIndex(candidate => candidate.id === params.id) + 1) % people.length]!;
  return (
    <Column gap={12} padding={20}>
      <Breadcrumb />
      <Card>
        <Column gap={6} padding={16}>
          <Text size={20} weight={600}>{person?.name ?? "Unknown person"}</Text>
          <Text>{person?.role ?? `No one has the id ${params.id}.`}</Text>
          <Likes />
        </Column>
      </Card>
      <Row gap={8}>
        <Button variant="outline" onClick={() => router.pop()}>Back</Button>
        <Button onClick={() => router.push("person", { id: next.id })}>Next: {next.name}</Button>
        <Button variant="outline" onClick={() => router.popToRoot()}>All people</Button>
      </Row>
      <Text size={12} color="#71717a">Escape, Alt+Left (Cmd+[ on macOS) or the mouse back button go back; Alt+Right (Cmd+]) forward.</Text>
    </Column>
  );
}

let profileDirty = false;
let adminEnabled = false;
/** The open "discard changes?" question: the pending guard resolves with the answer. */
let leaveQuestion: ((leave: boolean) => void) | undefined;

/** Leaving Profile with unsaved changes waits for an answer; the navigation stays pending meanwhile. */
const confirmLeave: NavigationGuard = () => {
  if (!profileDirty) return;
  return new Promise<boolean>(resolve => {
    leaveQuestion = leave => {
      leaveQuestion = undefined;
      if (leave) profileDirty = false;
      resolve(leave);
    };
    tabs.invalidate();
  });
};

/** The layout of every settings page: its links resolve relative to /settings, its pages show in the outlet. */
function SettingsLayout() {
  return (
    <Column gap={8} padding={20} style={{ flex: 1 }}>
      <Text size={20} weight={600}>Settings</Text>
      <Row gap={12}>
        <Link to=".">General</Link>
        <Link to="./profile">Profile</Link>
        <Link to="./admin">Admin</Link>
        <Link to="./about">About this example</Link>
      </Row>
      <Outlet />
    </Column>
  );
}

function GeneralSettings() {
  return (
    <Column gap={10} style={{ padding: { top: 8 } }}>
      <Link to="/people/3">Jump to Grace Hopper (switches tab)</Link>
      <Switch label="Enable Admin" checked={adminEnabled} onCheckedChange={next => (adminEnabled = next)} />
    </Column>
  );
}

function ProfileSettings() {
  return (
    <Column gap={10} style={{ padding: { top: 8 } }}>
      <Switch label="Unsaved changes" checked={profileDirty} onCheckedChange={next => (profileDirty = next)} />
      <Text size={12} color="#71717a">With unsaved changes, leaving this page asks first.</Text>
    </Column>
  );
}

function AdminSettings() {
  return <Text>Admin tools (reached only with Admin enabled in General).</Text>;
}

function AboutScreen() {
  return (
    <Column gap={10} style={{ padding: { top: 8 } }}>
      <Text>Each tab keeps its own stack, and hidden screens stay alive: switch tabs and come back.</Text>
    </Column>
  );
}

export const tabs = createTabRouter({
  transition: "slide",
  keepAlive: { max: 10 },
  tabs: {
    people: {
      title: "People",
      routes: {
        people: route("/", () => <PeopleList />),
        person: route("/people/:id", PersonScreen, { title: r => people.find(p => p.id === r.params.id)?.name ?? "Person" }),
      },
    },
    settings: {
      title: "Settings",
      routes: {
        settings: route("/settings", SettingsLayout, {
          title: "Settings",
          children: {
            general: route("", GeneralSettings),
            profile: route("profile", ProfileSettings, { title: "Profile", beforeLeave: confirmLeave }),
            admin: route("admin", AdminSettings, { title: "Admin", beforeEnter: () => adminEnabled || "/settings" }),
            about: route("about", AboutScreen, { title: "About" }),
          },
        }),
      },
    },
  },
});

export function App() {
  const stack = tabs.current;
  return (
    <Window title="Router" width={560} height={480} minWidth={360} minHeight={360} onCloseRequest={tabs.onCloseRequest}>
      <TitleBar
        title={stack.title() ?? tabs.title(tabs.active)}
        {...(tabs.current.canGoBack() ? { onBack: () => tabs.back() } : {})}
      />
      <TabRouterView router={tabs} />
      <AlertDialog
        open={leaveQuestion !== undefined}
        title="Discard your changes?"
        description="Profile has unsaved changes."
        cancelLabel="Stay"
        actionLabel="Discard"
        onCancel={() => leaveQuestion?.(false)}
        onAction={() => leaveQuestion?.(true)}
      />
    </Window>
  );
}
