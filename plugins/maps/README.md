# @tarve/plugin-maps

Interactive slippy maps for [Tarve](https://github.com/omarcosr/tarve) apps, over the tile server you choose.

```tsx
import { Window, createApp } from "@tarve/core";
import maps, { MapView, Marker, Polyline } from "@tarve/plugin-maps";

const tiles = {
  url: "https://tile.openstreetmap.org/{z}/{x}/{y}.png",
  attribution: { text: "© OpenStreetMap contributors", href: "https://www.openstreetmap.org/copyright" },
  maxZoom: 19,
};

const app = createApp(() => (
  <Window title="Map">
    <MapView tiles={tiles} center={[38.7223, -9.1393]} zoom={12} label="Lisbon">
      <Marker position={[38.7223, -9.1393]} label="Lisbon" />
      <Polyline positions={[[38.7223, -9.1393], [38.6979, -9.2069]]} color="#dc2626" />
    </MapView>
  </Window>
), { plugins: [maps], userAgent: "LisbonMap/1.0 (+https://example.com/contact)" });
```

`bun add @tarve/plugin-maps` (or `npm install`). It needs `@tarve/core` 0.16 or later and runs on Windows, Linux and Android, under Bun, Node.js and txiki.js. macOS is not a published target: there `setup` fails with `MapsUnsupportedError` (the app's `onError`, `source: "plugin"`) and a `MapView` throws it.

## Tile providers

No tile server is built in: the app names one, and must follow its terms. `tiles.url` is a template with `{z}`, `{x}`, `{y}` (`{-y}` for TMS rows), `{s}` (one of `subdomains`), `{r}` (`@2x` on a high-density screen) and any `{name}` of `params` (an API key, a style). `tiles.attribution` is required and always shown in the map's corner (a link when it has `href`).

The example above uses the OpenStreetMap Foundation's servers, which ask for the attribution shown and allow light use only: read the [tile usage policy](https://operations.osmfoundation.org/policies/tiles/) (no heavy use, no bulk downloads or prefetching, honour the cache headers, which the map does). It also asks for a User-Agent that identifies the app: set `createApp`'s `userAgent` (Go: `Options.UserAgent`) to the app's name, version and a contact, as above; the runtime sends it with `(tarve/<version>)` after it on remote image (tile) and media requests (without it, the app's package name and version, else its app id); `fetch`, the updater and WebSocket connections don't send it. For an app with many users, take a commercial provider or run your own tile server.

Other `tiles` fields: `minZoom`/`maxZoom` (the levels the server has; the map zooms past `maxZoom` by scaling its tiles, and out at most one level below `minZoom`), `tileSize` (256, or 512 for sources that serve that), `subdomains`, `retina` (`"auto"` by default when the URL has `{r}`), `params`.

## The map

`<MapView>` fills its parent (`flex: 1`; `style` overrides). Props:

- `tiles` (required), `center` (`[lat, lng]` or `{ lat, lng }`), `zoom` (fractional), or `bounds` to start showing an area; a later different `center` or `zoom` moves the map there.
- `minZoom`, `maxZoom`, `controls` (zoom buttons, default on), `background`, `label` (accessible name, "Map").
- `onViewChange(view)` after each move ends, `onMove(view)` each frame while it moves (`view`: `center`, `zoom`, `bounds`), `onClick({ position, x, y })` for a press that did not drag, `onTileLoad`, `onTileError`.
- `ref`: a `MapController` with `view`, `setView({ center, zoom }, { animate, duration })`, `panBy(x, y)`, `zoomIn()`/`zoomOut()`, `fitBounds(bounds, { padding, maxZoom })`, `project(position)` and `unproject(point)` (px in the map), `reloadFailedTiles()`.
- `app`: the app or `openWindow` window the map is in, when it is not the one the plugin was installed in.

Input: drag to pan and throw to fling (none under the system's reduced-motion setting), the wheel or a trackpad zooms at the pointer (fractional, eased), two fingers pinch, a double click zooms in (Shift: out). The map is focusable (`role="application"`, roledescription "map"): the arrows pan (Shift: half a view), `+`/`=` and `-` zoom, and after a move made with the keyboard or the buttons screen readers hear the zoom and centre (`announce={false}` turns it off; a function says your own words).

Children: `<Marker position anchor? label? onPress?>` (any view, or a pin; `anchor` is the point of its box on the position, bottom centre by default; Tab reaches each marker, named by `label` ("Marker" for a pin), and a click, a tap, Enter or Space calls `onPress`), `<Polyline positions>`, `<Polygon positions>` (one ring, or a ring and its holes), `<Circle center radius>` (metres). Shapes take `color`, `width` (screen px), `opacity`, `fill`, `fillOpacity` and `dash`.

## How it draws, and what it costs

Each tile is an `Image` node: the runtime fetches it once painted, off the UI thread, decodes it at the size drawn and keeps it in its image cache. The tiles of a zoom level sit in one layer, moved and scaled by a transform: a pan or zoom frame sets that transform (one small `setNodes`) and renders nothing; the tree changes only when tiles come into view or leave it. Between levels the tiles scale (fractional zoom); a new level fades in over the one before, which goes once each new tile in view has shown or failed. A level kept under the new one only drops the tiles that leave the view, so a jump of many levels costs the tiles held, not the thousands of its own the view would cover. Markers move the same way; shapes are one SVG laid out at the zoom the view settled on, scaled while it moves. A map costs nothing until it is rendered, and nothing per frame while it stands still.

## Network, cache and offline

Tiles come through the runtime's own HTTP client, so the system's proxy settings (WinHTTP's on Windows, the desktop portal's on Linux, PAC included) and the system's certificate store apply, as for any `Image`. Responses go to the runtime's disk cache (256 MB, oldest out first) as their headers allow: `Cache-Control: max-age` (else `Expires`) keeps a tile fresh, after which it is reused once the server confirms it (`ETag`/`Last-Modified` → `304 Not Modified`); a `304` updates the headers kept and leaves the others; the `Age` a tile arrives with counts against its `max-age`; `no-store`, `private` and `Vary: *` are never kept, and replace a tile kept before. Offline, a tile the cache holds shows even when stale, unless its response said `no-cache` or `must-revalidate`; one it does not hold is reported to `onTileError` and the map's background shows there, and failed tiles are asked for again when the system says it is back online (`app.onNetworkChange`) or on `reloadFailedTiles()`.

## Tests

`bun test ./plugins/maps` runs the unit tests (projection, tiles, camera with a controlled clock, and `MapView` against a bridge that keeps the native tree). `bun run smoke:maps` opens real windows against a tile server on this computer: tiles load, the wheel and keyboard move the map, a failed tile is reported, and the disk cache revalidates and serves stale tiles once the server is gone. `bun run smoke:runtime-parity maps` checks Node.js and txiki.js executables against Bun, and `bun run bench:maps` measures pan and zoom frame times (its tile server runs in a process of its own).
