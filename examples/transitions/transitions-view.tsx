// The transitions example's view: a photo list whose cards fly into a detail page and back
// (<SharedElement> across a @tarve/router stack), and a stepper whose pages cross-fade, slide
// or scale (<ContentTransition>). transitions.tsx runs it; packages/transitions/bench/frames.tsx
// times its frames.
import { Button, Column, Pressable, Row, Scroll, Text, Window } from "@tarve/core";
import { createStackRouter, route, type ScreenProps } from "@tarve/router";
import { ContentTransition, SharedElement, type TransitionType } from "@tarve/transitions";
import { TransitionRouterView } from "@tarve/transitions/router";

interface Photo { id: string; title: string; colour: string }
export const photos: Photo[] = Array.from({ length: 24 }, (_, index) => ({
  id: String(index + 1),
  title: `Photo ${index + 1}`,
  colour: `hsl(${(index * 37) % 360}, 70%, 55%)`,
}));

function PhotoList({ router }: ScreenProps) {
  return (
    <Scroll id="photo-list" style={{ flex: 1 }}>
      <Column gap={8} padding={16}>
        <Text size={20} weight={600}>Photos</Text>
        {photos.map(photo => (
          <Pressable key={photo.id} id={`row-${photo.id}`} gap={12} style={{ direction: "row", align: "center", padding: 6, radius: 10, hover: { background: "#f4f4f5" } }}
            onClick={() => { router.push("photo", { id: photo.id }); }}>
            <SharedElement id={`photo-${photo.id}`} style={{ width: 56, height: 56, radius: 12, background: photo.colour }} />
            <Text>{photo.title}</Text>
          </Pressable>
        ))}
      </Column>
    </Scroll>
  );
}

function PhotoPage({ params, router }: ScreenProps<{ id: string }>) {
  const photo = photos.find(candidate => candidate.id === params.id) ?? photos[0]!;
  return (
    <Column gap={12} style={{ flex: 1 }}>
      <SharedElement id={`photo-${photo.id}`} style={{ height: 240, radius: 0, background: photo.colour }} />
      <Column gap={8} padding={16}>
        <Text size={20} weight={600}>{photo.title}</Text>
        <Text color="#71717a">It flew here from its row; going back sends it home, from wherever it is.</Text>
        <Button id="back" variant="outline" onClick={() => router.pop()}>Back</Button>
      </Column>
    </Column>
  );
}

export const gallery = createStackRouter({
  id: "gallery",
  routes: {
    list: route("/", PhotoList),
    photo: route("/photos/:id", PhotoPage),
  },
});

const steps = ["Welcome", "Pick a plan", "Payment", "Done"];
const types: TransitionType[] = ["slide", "crossfade", "scale"];
const state = { step: 0, direction: "forward" as "forward" | "backward", type: "slide" as TransitionType };

function go(by: number) {
  const next = Math.min(steps.length - 1, Math.max(0, state.step + by));
  if (next === state.step) return;
  state.direction = by > 0 ? "forward" : "backward";
  state.step = next;
}

function Stepper() {
  return (
    <Column gap={12} padding={16} style={{ width: 320, borderWidth: { left: 1 }, borderColor: "#e4e4e7" }}>
      <Text size={20} weight={600}>Steps</Text>
      <Row gap={6}>
        {types.map(type => (
          <Button key={String(type)} size="sm" variant={state.type === type ? "default" : "outline"} onClick={() => { state.type = type; }}>{String(type)}</Button>
        ))}
      </Row>
      <ContentTransition id="steps" value={state.step} type={state.type} direction={state.direction} style={{ height: 160, radius: 12, background: "#f4f4f5" }}>
        <Column gap={6} padding={16} style={{ flex: 1, justify: "center" }}>
          <Text size={12} color="#71717a">{`Step ${state.step + 1} of ${steps.length}`}</Text>
          <Text size={18} weight={600}>{steps[state.step]!}</Text>
        </Column>
      </ContentTransition>
      <Row gap={8}>
        <Button id="previous" variant="outline" onClick={() => go(-1)}>Previous</Button>
        <Button id="next" onClick={() => go(1)}>Next</Button>
      </Row>
    </Column>
  );
}

export function App() {
  return (
    <Window title="Tarve transitions" width={900} height={600} style={{ background: "#ffffff" }}>
      <Row style={{ flex: 1, minHeight: 0, align: "stretch" }}>
        <TransitionRouterView router={gallery} type="crossfade" style={{ flex: 1 }} />
        <Stepper />
      </Row>
    </Window>
  );
}
