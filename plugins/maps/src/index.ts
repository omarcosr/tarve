// @tarve/plugin-maps: an interactive slippy map over the app's own tile source.
//
//   import maps, { MapView, Marker } from "@tarve/plugin-maps";
//   createApp(() => <Window><MapView tiles={{ url, attribution }} center={[38.72, -9.14]} zoom={12} /></Window>, { plugins: [maps] });
import { definePlugin } from "@tarve/core";
import { assertSupported, installApp } from "./registry";

const maps = definePlugin({
  name: "@tarve/plugin-maps",
  version: "0.17.3",
  namespace: "maps",
  tarvePluginApi: 1,
  root: import.meta.dirname,
  setup(ctx) {
    assertSupported(ctx.target);
    ctx.onClosed(installApp(ctx.app));
    return {};
  },
});

export default maps;
export { MapView, type MapClickEvent, type MapController, type MapViewProps, type MapViewState, type MoveOptions, type TileErrorEvent, type TileEvent } from "./map-view";
export { Circle, Marker, Polygon, Polyline, type CircleProps, type MarkerProps, type PolygonProps, type PolylineProps, type ShapeStyle } from "./overlays";
export { boundsOf, fitBounds, metersPerPixel, project, unproject, type LatLng, type LatLngBounds, type LatLngBoundsInput, type LatLngInput, type Point } from "./projection";
export { tileUrl, type TileSource } from "./tiles";
export { MapsUnsupportedError } from "./registry";
