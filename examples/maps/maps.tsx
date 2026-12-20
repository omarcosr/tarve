// @tarve/plugin-maps: an interactive map with markers, a route, an area and a circle.
// Run: `tarve run maps/maps.tsx` (from examples/). Without TARVE_MAP_TILES it serves demo tiles
// from this computer; with it, the map shows that provider (give its attribution too):
//   TARVE_MAP_TILES="https://tile.example.com/{z}/{x}/{y}.png" TARVE_MAP_ATTRIBUTION="© Example" tarve run maps/maps.tsx
// Drag, fling, wheel or pinch; focus the map (Tab) and use the arrows, + and -.
import { Button, Column, Row, Text, View, Window, createApp, createRef } from "@tarve/core";
import maps, { Circle, MapView, Marker, Polygon, Polyline, boundsOf, type LatLng, type MapController, type MapViewState } from "@tarve/plugin-maps";
import { serveDemoTiles } from "./demo-tiles";

const demo = process.env.TARVE_MAP_TILES ? undefined : await serveDemoTiles();
const tiles = demo
  ? { url: demo.url, attribution: demo.attribution }
  : { url: process.env.TARVE_MAP_TILES!, attribution: process.env.TARVE_MAP_ATTRIBUTION ?? "" };

const places: { name: string; position: [number, number] }[] = [
  { name: "Lisbon", position: [38.7223, -9.1393] },
  { name: "Porto", position: [41.1579, -8.6291] },
  { name: "Coimbra", position: [40.2033, -8.4103] },
  { name: "Faro", position: [37.0194, -7.9304] },
];
const route = places.slice(0, 3).map(place => place.position);
const map = createRef<MapController>();
let view: MapViewState | undefined;
let picked: LatLng[] = [];

function Pin({ name }: { name: string }) {
  return (
    <Column align="center">
      <View style={{ background: "#111827", radius: 6, padding: { top: 3, bottom: 3, left: 8, right: 8 } }}>
        <Text size={12} color="#ffffff">{name}</Text>
      </View>
      <View style={{ width: 2, height: 10, background: "#111827" }} />
    </Column>
  );
}

function App() {
  return (
    <Window title="Maps" width={1000} height={700}>
      <Column flex={1}>
        <Row gap={8} padding={10} align="center">
          <Button onClick={() => map.current?.fitBounds(boundsOf(places.map(place => place.position)))}>Show all</Button>
          <Button variant="outline" onClick={() => map.current?.setView({ center: places[0]!.position, zoom: 13 })}>Lisbon</Button>
          <Button variant="outline" onClick={() => { picked = []; app.update(); }}>Clear points</Button>
          <Text size={13}>{view ? `Zoom ${view.zoom.toFixed(2)} · ${view.center.lat.toFixed(4)}, ${view.center.lng.toFixed(4)}` : ""}</Text>
        </Row>
        <MapView
          ref={map}
          tiles={tiles}
          bounds={[[36.9, -9.6], [42.2, -6.1]]}
          label="Map of Portugal"
          onViewChange={next => { view = next; app.update(); }}
          onClick={event => { picked = [...picked, event.position]; app.update(); }}
        >
          <Polygon positions={[[38.9, -9.5], [39.3, -9.0], [38.8, -8.6], [38.5, -9.0]]} color="#7c3aed" />
          <Polyline positions={route} color="#dc2626" width={4} dash={[10, 6]} />
          <Circle center={places[3]!.position} radius={25_000} color="#0891b2" />
          {places.map(place => (
            <Marker key={place.name} position={place.position} anchor={[0.5, 1]}><Pin name={place.name} /></Marker>
          ))}
          {picked.map((position, index) => <Marker key={`picked-${index}`} position={position} label={`Point ${index + 1}`} />)}
        </MapView>
      </Column>
    </Window>
  );
}

const app = createApp(App, { plugins: [maps] });
await app.closed;
await demo?.close();
