import { Button, darkTheme, signal, Text, Window } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Window", {
  base: () => <Window title="w" width={400} height={300}><Text>w</Text></Window>,
  scenarios: {
    // go/parity/fixtures.tsx bar: frameless, rounded chrome, an acrylic backdrop.
    bar: () => (
      <Window title="bar" width={800} height={48} frameless chrome="roundSmall" backdrop={{ material: "acrylic", keepWhenInactive: true, tint: "#20202080" }}>
        <Text>bar</Text>
      </Window>
    ),
    themed: () => (
      <Window title="themed" width={640} height={480} theme={darkTheme} minWidth={320} minHeight={240} position="top-left" resizable={false} style={{ padding: 16 }}>
        <Text>dark</Text>
      </Window>
    ),
    // A gradient paints over the window's own colour, which the root holds: native clears the
    // window with the root's colour.
    gradientSeeThrough: () => (
      <Window title="clear" width={400} height={300} backdrop="transparent" className="bg-gradient-to-b from-black/60 to-transparent">
        <Text>clear</Text>
      </Window>
    ),
    gradientCss: () => (
      <Window title="css" width={400} height={300} style={{ background: "linear-gradient(to right, red, blue)" }}>
        <Text>css</Text>
      </Window>
    ),
    gradientCssClass: () => (
      <Window title="css class" width={400} height={300} className="bg-[linear-gradient(to_right,red,blue)]">
        <Text>css class</Text>
      </Window>
    ),
    // A state's background takes the gradient's place, as on a div; layers alone lie over it.
    gradientStates: () => (
      <Window title="states" width={400} height={300} className="bg-gradient-to-b from-blue-500 to-blue-500 hover:from-red-500 inactive:bg-red-500"
        style={{ active: { backgroundLayers: ["#ff000080"] } }}>
        <Text>states</Text>
      </Window>
    ),
    gradientStateColour: () => (
      <Window title="state colour" width={400} height={300} className="bg-gradient-to-b from-blue-500 to-blue-500 hover:bg-red-500" style={{ backgroundLayers: ["#00ff0080"] }}>
        <Text>state colour</Text>
      </Window>
    ),
    // From a colour to a gradient and back.
    gradientChanges: {
      render: () => {
        const step = signal(0);
        return (
          <Window title="changes" width={400} height={300} className={step.value % 2 === 0 ? "bg-red-500" : "bg-gradient-to-b from-red-500/50 to-transparent"}>
            <Button id="next" onClick={() => { step.value += 1; }}>next</Button>
          </Window>
        );
      },
      steps: [fire("next", "onClick"), fire("next", "onClick"), fire("next", "onClick")],
    },
  },
});
