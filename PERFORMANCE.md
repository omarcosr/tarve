# Performance measurements

Run `bun run build` followed by `bun run bench`. The benchmark uses the host Rust release library, opens a real GPU-backed window, and writes `work/benchmark.json`.

**Project rule:** no change may make performance worse (runtime, startup, first launch, CPU, GPU or memory). Binary size never justifies a regression: a size optimization ships only with zero measured cost, benchmarked before and after. See `AGENTS.md`.

## Cross-framework benchmark (`bench/frameworks`)

The same app in Tarve, Electron, Tauri, Flutter, Dioxus Native and egui, measured from outside the process (`bench/frameworks/README.md`: method, the eight metrics, every run). The goal is Tarve 1st on all eight. Progress log, newest first; each row is one change, measured before and after on the same machine (Core Ultra 7 255HX, RTX 5070 Laptop, Windows 11, 125%, 240 Hz).

### 2026-11-21: update of 2,000 rows (metric 8), 5th → 1st

The benchmark's "Update" click changes the label of every row of a 2,000-row list (6,000 nodes). Click-to-pixel median, Tarve · Bun: **66.1 → 25.5 ms** (Electron 26.9, Tauri 28.4, egui 34.3); Tarve · txiki: 270.9 → ~114 ms.

| Change | Where | Measured effect |
| --- | --- | --- |
| Items whose texts alone changed are patched, not compiled again (`memo.ts` `sameVNodeExceptText`, `reconciler.ts` `patchTexts`, `markTextSlot` on `Text`) | JS | Headless (`bench/render`, every row's label changes): compile on txiki 227 → 74 ms, on Bun 9.4 → 2.4 ms. In the app: render 13.5 → 7.8 ms (Bun), 208 → 84 ms (txiki). |
| Automatic memo skips items whose own type is not pure (`pureRoot`): they never hit and only paid for the cache | JS | Part of the row above. |
| Texts patched in place go to native as packed `setNodes` text sets instead of a patch of whole nodes (`shadow.ts` `splitTextSets`) | JS → native | Native apply 5.3 → 1.3 ms. |
| A fixed-height box stretched across a column whose width nothing inside sets is a layout boundary (`tree.rs` `stretched_across_fixed_width`) | native | `layout_bench`: layout 25.0 → 15.0 ms (no full-tree flexbox over 2,000 rows). |
| Text changes inside offscreen layout boundaries lay out after the frame is presented (`tree.rs` `defer_offscreen_texts`, `finish_deferred_layout`; `runtime.rs` `redraw_frame`) | native | `layout_bench`: layout before the frame 15.0 → 2.5 ms; the other ~14.7 ms run right after present, before any event is read. Total CPU is unchanged; the visible rows reach the screen first. |
| A mouse press or release tells assistive technology after the next frame instead of before handling the release (`runtime.rs` `accessibility_after_frame`) | native | With an accessibility client active (as on this machine), the whole-tree accessibility update on press (~12 ms) no longer delays the click; click-to-pixel 38–40 → 25–29 ms. Without a client it costs nothing either way. |

Tests: `auto-memo.test.tsx` (patched renders equal fresh compiles, render after render), `app/shadow.test.tsx` (`splitTextSets`), `native/src/tests/deferred_layout.rs` (a deferred layout ends exactly where a whole layout does; a later `compute` finishes it first). Verified live: the bench window after clicks and a 60-step scroll shows the new labels in rows that were offscreen when they changed.

Tools added for the next steps: `bench/render` (JS cost of one update on Bun, Node and txiki without a window; `DUMP=<dir>` writes the document and patch) and `native/src/tests/layout_bench.rs` (native patch/layout/paint of that patch; `TARVE_LAYOUT_PROFILE=1` samples it with `crate::profiler`).

Still behind: disk size (metric 1, lowest priority: egui 3.5 MB, Tauri 4.1 MB, Tarve · txiki 11.5 MB) and idle RAM with 2,000 rows (metric 5: egui 70.9 MB, Tarve · txiki `lowPower` 89.3 MB).

### 2026-11-22: idle RAM with 2,000 rows (metric 5) and more update margin

Full run (5 per cell, windows now opened in the work area's top-left corner): Tarve is 1st in 7 of 8 metrics; only disk size is behind (lowest priority). Update: Tarve · Bun 20.6 ms, Node 20.8, Tauri 28.5, Electron 28.6. Idle RAM with the list: Tarve · txiki `lowPower` 62.1 MB. egui and Flutter stopped rendering on this machine during the session (blank windows: their OpenGL/ANGLE path), so their rows in `bench/frameworks/README.md` are from the run before; in the last session where egui still ran, the two were within noise of each other (Tarve 66, egui 65–70), so metric 5 is a lead to confirm, not a settled one.

Where the 2,000-row list's memory went, and what each change took off (txiki `lowPower`, private working set, harness; commit where measured differently):

| Change | Effect |
| --- | --- |
| Texts far offscreen give their shaped layouts back after the frame (`TextEngine::evict`, `Tree::evict_offscreen_texts`); they shape again before they paint or at a new width | commit −9 MB, private WS −2.5 MB |
| Memo entries keep their nodes, not `[id, node]` pairs; ids only when they differ | JS commit −2 MB |
| Equal compiled styles under the same inherited font are one object; leaves share one frozen empty `children`; automatic memos keep the item as props | JS commit −5 MB (6,004 style objects → 7); compile faster |
| Preshape workers' `LayoutContext`s are fresh after each batch (allocated on scoped threads, kept, never reused) | −4.5 MB |
| Taffy keeps each node's style in an `Arc`; nodes with the same interned style, kind and scroll orientation share it | native tree 8.9 → 5.8 MB, −3 MB |
| No nested memo entries for a few (≤ 4) children of a stable memoized item (kept when it recompiles or cannot be stored) | JS commit −11 MB with the above; compile Bun 4.0 → 2.9 ms, txiki 79 → 73 ms |
| First document writes each node style once (`styles` table before the root, protocol 64) | 1.9 → 0.6 MB of JSON; txiki JSON 25.5 → 12.7 ms; first frame with the list txiki ~470 → ~390 ms |

Measured and dropped: building the first document's JSON piece by piece (`encodeJson`, to avoid one 2 MB string on QuickJS) left the start-up working set unchanged and the commit 6 MB higher; a cheaper `sameSlot` was within noise.

Tools: `bench/render/memory.ts` (JS memory per stage, any runtime, sampled from outside), `MEMORY=1` in `bench/frameworks/tarve/cross.tsx` (memory stages, plus `nativeLiveMb` under `TARVE_ALLOC_TRACE`), `layout_memory` in `native/src/tests/layout_bench.rs` (native heap by part, after eviction).

What is left in the list's memory (txiki `lowPower`): JS ~22 MB of working set at start (QuickJS keeps ~13 MB committed after the first `JSON.stringify` until its allocator sees activity again), the native tree ~18 MB for 6,000 nodes (`Node` is 720 bytes, taffy's per-node cache 384, ids stored several times), and the CPU renderer's frame buffers (~13 MB, the same with an empty screen).

### 2026-11-21, later: widening the update margin

The full run after the commit above put Tarve · Node at 25.4 ms against Electron at 25.6 ms: a tie, not a lead. A timeline with epoch timestamps (native mouse-up, JS click, commands arriving, frame presented) split one click as mouse-up → JS click handler 0.5 ms → compile done ~9 ms → commands at native ~4 ms later (diff and send) → apply ~2.3 ms → frame ~4.5 ms → vblank and DWM. Changes since:

| Change | Measured effect |
| --- | --- |
| The diff collects text-only nodes itself (`diff.ts` `textOnly`, `shadow.ts` `reconciliationCommands`) instead of flattening them into a patch first | no flat copy per text |
| Text sets are sent before the patch of the other nodes, so a frame native draws between the two can never show the patch half (the benchmark's marker) without the texts | correctness of the measurement; before this, a frame between the two commands could have shown the marker early |
| Layouts of texts set in place are freed after the frame (`TextEngine::retired`, `Tree::release_retired_text`) | `layout_bench` apply 2.06 → 0.66 ms (freeing 2,000 parley layouts was 40% of it) |
| `width_independent` is asked once per column per pass, and rows share their parent's scroll offset (`offscreen_and_plain`) | `layout_bench` layout before the frame 2.47 → 1.64 ms |
| JS: fewer allocations per patched row (scratch lists, in-place pairs and props, lazy position strings), cheaper `isVNodeLike` | within noise headless (Bun compile ~3.8–4.2 ms) |

Three interleaved runs after these: Tarve · Node 24.7–24.8 ms, Tarve · Bun 24.8–25.5 ms, Electron 25.4–27.5 ms, Tauri 28.7 ms. Still too close to call a lead.

Next steps found on the way:
- In the app, compile takes ~7 ms between clicks 180 ms apart but ~5 ms when updates run back to back (`STATS_N=200 STATS_GAP=1` in `bench/frameworks/tarve/cross.tsx`): a cold CPU or caches after idle, not code.
- The JS left per row is spread thin (`bun --cpu-prof` on `bench/render`): `visitMemo`, `sameData`, `restore`, `seeMemo`, object spreads. Bigger wins need fewer per-row steps: e.g. reuse whole runs of unchanged sibling items, or keep `ids`/`nodes` maps across renders instead of rebuilding 6,000 entries.
- Native left: `compute_within_boundaries` and `defer_offscreen_texts` still scan all 6,000 entries for dirty ones; a list of dirty ids would make the pass proportional to the change.
- Metric 5 (RAM with 2,000 rows): `native/src/tests/layout_bench.rs` has a `layout_memory` probe (counting allocator: `--no-default-features --features fxhash`) that splits document, tree, layout+text and display list; not run yet.
- Txiki update (~114 ms) is QuickJS running the same compile; it is not the best variant for metric 8 but is far from the others.

## Current measurement

Windows x64, Bun 1.4.1, AMD Ryzen 7 9800X3D. The workload contains 2,000 rows / 6,005 native nodes; 67 nodes are visible. Each row contains text and an interactive button. The benchmark discards five warm-up samples and collects 60 samples for each operation.

| Operation | Original full-tree update | Current property patch |
| --- | ---: | ---: |
| State update, median | 35.92 ms | 11.96 ms |
| State update, p95 | 42.41 ms | 14.51 ms |
| Scroll, median | 1.13 ms | 0.92 ms |
| Scroll, p95 | 1.97 ms | 1.09 ms |
| New frames while idle | 0 | 0 |

These are input/update dispatch to native frame-notification times, including Bun/FFI and presentation scheduling. They are not photon latency, universal FPS guarantees, or results from other hardware. Recent update runs on the same machine have ranged from 11.79 to 15.37 ms median, so the current value is one run rather than a fixed performance promise. In that run, TSX tree construction took 5.78 ms median and diffing took 1.54 ms median. The first window took 562 ms. The earlier patch implementation once measured 8.57 ms median; repeatability across machines remains unverified.

A previous fixed-height `VirtualList` run with 50,000 records kept at most 97 native layout nodes during initial view, mid-list scroll and bottom-list interaction in the real-window smoke test. The current example uses 500 records and taller padded rows. Native scroll events trigger updates for virtual lists; ordinary `Scroll` elements paint directly without rebuilding the TSX tree. A virtual list waits for the updated visible rows before scheduling its next frame.

## Memory

### Native Windows D3D11 GPU renderer

> **Por que o D3D11 continua:** é o caminho padrão de `auto`/`gpu` no Windows e evita o custo-base de `wgpu + D3D12` (~90 MB a mais de working set na medição abaixo). Reavaliar a remoção só se a base de memória do Vello/wgpu cair a um nível comparável ou se a manutenção do D3D11 passar a custar mais que esse ganho.

Windows x64, Bun 1.4.2, Ryzen 7 9800X3D, Counter 620x520, usando o mesmo pacote release local para os três modos. Cada processo estabilizou por 4 s; CPU foi amostrada por mais 3 s. A linha D3D11 é o caminho normal de `renderer: "gpu"`/`"auto"` no Windows sem `WGPU_BACKEND`; a linha DX12 força o renderer legado com `WGPU_BACKEND=dx12`.

| Renderer | Working set | Private bytes | Threads | Handles | CPU idle (um core) |
| --- | ---: | ---: | ---: | ---: | ---: |
| **D3D11/DXGI nativo** | **82.2 MB** | 309.7 MB | 79 | 596 | **0.52%** |
| Vello/WGPU DX12 legado | 172.1 MB | 493.9 MB | 39 | 519 | 1.04% |
| vello_cpu + softbuffer | 48.1 MB | 139.6 MB | 26 | 270 | 0.00% |

Uma execução D3D11 imediatamente anterior mediu 85.4 MB de working set e 0.00% de um core no mesmo Counter, portanto 82.2 MB deve ser tratado como uma amostra e não como promessa fixa. No run comparativo, o processo D3D11 carregou `d3d11.dll` sem `d3d12.dll` nem `vulkan-1.dll`; ao forçar o legado DX12, `d3d12.dll` apareceu e o working set ficou ~90 MB maior.

O backend D3D11 renderiza para um target BGRA associado ao flip-model swapchain, usa buffers de vértices/índices pequenos com crescimento sob demanda, atlas R8 de glifos limitado a quatro páginas de 1024x1024, cache de imagens limitado ao display list retido e, por padrão, sem MSAA (`msaa: 0`, bordas com franja de cobertura); `msaa: 2 | 4 | 8` liga multisampling em tiles de 256 px quando suportado. Não há os grandes buffers intermediários do Vello Classic nem o custo-base do `wgpu + D3D12` no caminho padrão do Windows. O renderer legado permanece disponível como fallback se a criação D3D11 falhar e como escape hatch explícito via `WGPU_BACKEND`.

No mesmo PC, um probe separado do GPUix 0.10.0 ficou em ~94.3 MB de working set vazio e ~95.8–97.6 MB com a UI de teste. Esses números são apenas contexto local: processos, drivers e workloads diferentes não tornam isso uma garantia de que Tarve sempre usará menos memória.

### Low-memory CPU renderer

Windows x64, Bun 1.4.2, Counter 620x520 executado a partir do pacote local no renderer CPU. O backend pode ser selecionado por `createApp(App, { renderer: "cpu" })`; `TARVE_RENDERER=cpu` continua disponível quando o app usa `renderer: "auto"`. A medição abaixo foi feita na revisão anterior do bridge, ainda com polling FFI não bloqueante de 4 ms, após o app estabilizar em idle; portanto ela é um limite histórico conservador e ainda não foi refeita após o wakeup event-driven:

| Metric | CPU renderer |
| --- | ---: |
| Working set | **46.9 MB** |
| Private bytes | 134.5 MB |
| Threads | 24 |
| CPU idle | **0.39% de um core** (~0.024% do CPU total de 16 threads) |

Esse modo mantém o Bun como runtime principal e continua suportando TypeScript/TSX, APIs Bun e pacotes npm. A redução vem de duas mudanças: o pump de eventos não cria mais um segundo Bun Worker, e o renderer `vello_cpu + softbuffer` evita inicializar `wgpu + Vello GPU`. O backend GPU continua disponível e permanece o padrão. Uma configuração explícita em `createApp` tem prioridade sobre `TARVE_RENDERER`; `"auto"` preserva o override por env para desenvolvimento/CI.

`JSCallback({ threadsafe: true })` foi retestado no Bun 1.4.2 como wake-only, inclusive com lifetime one-shot e FIFO continuando em `tarve_poll_event()`. Probes mínimos com `Bun.sleep()` não reproduziram o problema histórico, mas isso se mostrou um falso negativo: no app empacotado real, medido externamente pelo Windows (`Get-Process`/tempo de CPU do processo), o callback mantém aproximadamente um core inteiro ocupado em idle. O `Counter` ficou em ~98.9% de um core (~6.18% do CPU total de 16 threads) e o showcase `components` em ~103.7% de um core (~6.48% total). Após repackar exatamente os mesmos apps com o wakeup por named pipe, o `Counter` caiu para ~0.39% de um core (~0.024% total) e o showcase ficou em 0% na mesma janela de medição. Por isso o bridge de produção permanece no named pipe: ele só sinaliza a transição da FIFO de vazia para não vazia, enquanto o payload continua sendo drenado via FFI. Não há polling periódico nem Worker dedicado.

Os números abaixo são medições históricas do renderer GPU Vello/WGPU e usam um método diferente (executáveis standalone), portanto não devem ser tratados como comparação A/B direta com a tabela D3D11 atual.

Windows x64 measurements after 1.8 s idle, using the standalone release executables and Vulkan:

| Example | Working set | Private bytes |
| --- | ---: | ---: |
| Counter | ~203 MB | ~537 MB |
| Basic | ~207–215 MB | ~597 MB |

Before requesting wgpu's memory-oriented allocation strategy and limiting Vello shader initialization to one thread, the Counter executable measured about 266 MB working set / 842 MB private bytes. In an isolated Bun process, the old dedicated event Worker added roughly 15–16 MB working set and about 40 MB private bytes. It has since been removed: native events remain in a FIFO queue, a Windows named pipe wakes the Bun event loop only when work arrives, and the main runtime then drains the queue with non-blocking FFI calls.

## Modo leve (2026-10-18, Windows x64)

Ryzen 7 9800X3D, Bun 1.4.2, executáveis `tarve build` de `examples/bench/bench.tsx`, mediana de 3 execuções por célula
(`bun run bench:compare`). Memória, threads e CPU são lidos pelo Windows (`Get-Process`) nos marcadores `@mark` que o app
imprime, então Bun, Node.js e txiki.js são medidos do mesmo jeito; VRAM vem de `app.stats().native.memory.current.gpuMb`
(DXGI `QueryVideoMemoryInfo`, funciona com os contadores de desempenho do Windows desligados). *Private bytes* é a métrica
principal: depois do trim ocioso o working set fica em 2–11 MB em todas as combinações e não diferencia nada.

| Runtime · renderer | `components` private / threads | `fixed` (2.000 linhas) private / threads | CPU ocupado (`components`) | Primeiro frame (`components`) |
| --- | ---: | ---: | ---: | ---: |
| Bun · `auto` (D3D11, padrão) | 275 MB / 43 | 303 MB / 43 | 13.7% | 214 ms |
| Bun · `lowPower` (CPU) | 175 MB / 21 | 214 MB / 21 | 29.1% | 107 ms |
| Node.js SEA · CPU | 144 MB / 15 | 187 MB / 15 | 17.8% | 572 ms |
| txiki.js · `auto` | 175 MB / 37 | 193 MB / 37 | 15.5% | 210 ms |
| **txiki.js · `lowPower`** | **118 MB / 15** | **149 MB / 15** | 20.7% | 100 ms |

CPU ocioso: 0 frames e 0–1% de um core em todas as linhas (0–2 ticks de 15,6 ms do relógio de CPU do Windows na janela de
4,6 s; é o piso de resolução da medição, não trabalho periódico).

O que entrou:

- **`lowPower: true`** (`AppOptions`, herdado por `openWindow`): renderer CPU, `msaa: 0` e devolução do renderer ao
  minimizar. `renderer` e `msaa` explícitos continuam valendo. O trim do working set (`EmptyWorkingSet`) é opt-in via
  `memoryTrimDelay`/`TARVE_TRIM`: só move páginas para a standby list, não libera commit.
  Troca ~100 MB e ~22 threads de driver por mais CPU por frame ao animar/rolar (D3D11 continua sendo o padrão).
- **EcoQoS** (`native/src/lib.rs`, `power`): enquanto todas as janelas do processo estão minimizadas (`lowPower`) ou
  escondidas e nada toca (áudio/vídeo), o processo pede `ProcessPowerThrottling` ao Windows; quando uma janela volta, o
  controle retorna às heurísticas do sistema. Teste: `eco_qos_follows_the_windows_in_the_background`.
- **Minimizar com `lowPower`** devolve device, swap chain e texturas como `app.hide()` já fazia; restaurar reconstrói o
  device (primeiro frame em ~110–125 ms, `bun run smoke:minimized`). Ganho medido pequeno: `fixed` 33,4 → 23,6 MB de VRAM
  e −9 MB private; `components` e o smoke de 320×200 ficam em ~30 MB. Por isso só com `lowPower`.
- **`--smol`** em `tarve run|dev|build` (Bun: `--smol`; Node.js: `--optimize-for-size --max-semi-space-size=1`; txiki.js
  ignora). Bun: sem diferença mensurável (172 → 175 MB em `components`, 214 → 214 MB em `fixed`). Node.js: −12 MB em
  `components`, +4 MB em `fixed` e mais CPU ocioso por GC. Fica opcional; não é parte de `lowPower`.
- **`--trim`** (`--compile --trim`) é o padrão de `tarve build|package` no Bun que o suporta; `--no-trim` desliga, Node.js
  e txiki.js ignoram. Sem `--aot` ele não olha o código do app: tira só a linha de comando do Bun (`bun install`,
  `bun test`, `bun build`…), um bloco fixo de 68,2 MB (`examples/counter` 174,6 → 105,0 MB no Windows), e toda API do Bun
  e do Node.js continua (testado com `Bun[nome]`, `require(variável)`, `eval`, `process.binding`, `bun:ffi` e um app pack
  que chama APIs que o executável nunca chama). O executável aparado sai com código 70 sempre como `bun` (`BUN_BE_BUN`);
  em `Bun.build()` quando há `package.json`, `tsconfig.json` ou `jsconfig.json` no diretório de trabalho, no de um
  entrypoint ou num pai deles; com `BUN_INSPECT` quando há um deles no diretório de trabalho ou num pai (Bun 1.5.1 no
  Windows, igual com e sem console, acesso direto ou por chave computada, com ou sem plugins). Longe deles ambos
  funcionam. Um app que pode chamar `Bun.build()` ou cita `BUN_BE_BUN` fica com o runtime completo, salvo `--trim`
  explícito. A biblioteca nativa segue em zstd 12: o nível 19 economiza 0,6 MB, mas descomprime
  ~8 ms mais devagar na primeira abertura. Com `--aot` (experimental) o trim só entra com `--trim` e então tira também as
  APIs que o compilador não vê usadas, inclusive as que um app pack ou código em `eval` chamaria (`counter`: 87,9 MB); o
  `dlopen` do binding mantém o interpretador, e cada acesso `obj[chave]` dinâmico faz o trim manter APIs, então zerar
  esses acessos não reduziu o tamanho (medido: 66,2 MB antes e depois).

Achado em aberto: tanto escondida (`hide`) quanto minimizada, a janela mantém ~30 MB de memória de vídeo segundo o DXGI
mesmo sem device próprio. Por isso `bun run smoke:hidden` falha nesta máquina (36 → 35 MB; com a DLL do commit
`ac592b0`, sem as mudanças acima, 23 → 22 MB), então a falha já existia. O próximo passo é `ID3D11Debug::ReportLiveDeviceObjects` antes de soltar o device para ver se
algo ainda o referencia.

Não feito, com motivo:

- **Features Cargo para tirar syntect/comrak/rodio/vídeo**: o código da DLL (26 MB) é mapeado do arquivo e compartilhado, não
  conta em *private bytes*, e o working set ocioso já está em 2–8 MB depois do trim. Reduziria só o download.
- **Inicialização preguiçosa de sintaxe e fontes**: já é preguiçosa (`SyntaxSet` em `OnceLock` no primeiro `<Code>`; o
  fontique consulta as fontes do sistema sob demanda).
- **Atlas de glifos menor / MSAA opcional**: o MSAA já é opcional e desligado por padrão; as páginas R8 de 1024² (1 MB) do
  atlas já são criadas sob demanda.

## Startup and memory floor (0.3.x, Windows x64)

Measured on 2026-09-30 (Ryzen 7 9800X3D, RTX 5070 Laptop, Bun 1.4.2) with `tarve build` executables; medians of 3 runs. "First frame" is process start to the first presented frame.

| Scene | `cpu` | `auto` (D3D11) |
| --- | ---: | ---: |
| Empty window | ~52 ms | ~193 ms |
| 2,000-row list (6,000 nodes) | ~212 ms | ~332 ms |
| Components example | ~94 ms | ~287 ms |

- ~140 ms of the GPU path is `D3D11CreateDevice` (driver load). It now runs on a background thread from `tarve_start`, and the shaders ship precompiled.
- For the 2,000-row list the JS side spends ~48 ms building the tree and the native side ~10 ms parsing 1.96 MB of JSON (64% of it repeated styles), ~18 ms shaping text for every row and ~25 ms in taffy. Large lists should use `VirtualList`, which keeps only the visible rows as nodes.

Memory of an idle empty window, 4 s after start:

| Process | Private | Working set |
| --- | ---: | ---: |
| Bare compiled Bun (no Tarve) | ~72 MB | ~18 MB |
| Tarve, `cpu` | ~114 MB | ~43–64 MB |
| Tarve, `auto` (D3D11, NVIDIA) | ~338 MB | ~75–80 MB |

Of the ~42 MB private that Tarve adds on `cpu`, ~19 MB is Bun's FFI itself (any `bun:ffi` `dlopen` costs it), ~3.5 MB is loading `tarve_native.dll` and ~1.5 MB is the tree, text and layout; the rest is winit, UI Automation and DirectWrite. On `auto` the NVIDIA user-mode driver maps ~190 MB of images. Delay-loading the D3D/OpenGL/UIA DLLs for `cpu` apps was measured and dropped (~1 MB working set).

## 0.3.0 → main (Windows x64, compiled)

Measured on 2026-10-01 on the same machine with `bun run bench:compare` (`examples/bench/bench.tsx` compiled per version, median of 3 runs). "Busy" is 4 s of simulated wheel scrolling and pointer movement; CPU is a percentage of one core.

| Scene | Renderer | First frame | Working set | Private | Busy CPU |
| --- | --- | ---: | ---: | ---: | ---: |
| Empty window | `cpu` | 84 → 59 ms | 64 → 45 MB | 114 → 114 MB | 2.7 → 1.6% |
| Empty window | `auto` (D3D11) | 224 → 201 ms | 96 → 78 MB | 338 → 338 MB | 3.5 → 1.9% |
| 2,000-row list | `cpu` | 255 → 217 ms | 185 → 163 MB | 256 → 252 MB | 28.6 → 22.3% |
| 2,000-row list | `auto` (D3D11) | 400 → 332 ms | 213 → 193 MB | 492 → 486 MB | 69.6 → 17.7% |
| Components example | `cpu` | 124 → 94 ms | 96 → 76 MB | 170 → 178 MB | 26.6 → 18.8% |
| Components example | `auto` (D3D11) | 310 → 271 ms | 125 → 105 MB | 476 → 485 MB | 39.4 → 9.3% |

- Idle stays at 0 frames and ~0% CPU in every scene.
- The D3D11 busy-CPU drop is the blank-glyph cache fix: every visible space used to rebuild a font scaler each frame (~12.5 of 13.7 ms of frame CPU on the list). `bun run smoke:steady-frames` now fails if redrawing already-seen text rasterizes glyphs again (`glyphRasterizations` in the debug snapshot).
- The components example grew between the two versions (gradient section), so its private-memory row is not a like-for-like comparison.
- D3D11 dedicated GPU memory on main: ~51 MB empty, ~72 MB list, ~100 MB components.
- The `cpu` renderer's remaining scroll cost is `vello_cpu` re-rasterizing the whole window (~10.7 ms per frame on the list); damage-region redraws would be the next step there.
- Runs on a loaded desktop vary by 20–40% in first frame; compare versions in the same session.

## Startup of a 2,000-row list (2026-10-01)

Native breakdown after `072f0d5` (Windows x64, `cpu` and D3D11): JSON parse ~10 ms + validation ~3 ms, tree construction ~22 ms, first layout + text shaping ~50 ms (now overlapped with D3D11 device creation), first paint ~6 ms. The JS side spends ~65 ms building the tree; `JSON.stringify` of the 1.96 MB document is only ~1.4 ms of that.

Measured and dropped:
- **Parallel text shaping** (one font context per worker): shaping fell from ~24 to ~12 ms, but on D3D11 it is already hidden behind device creation, and each worker's font context loads its own copy of the font data, so glyph caches keyed by font identity filled again while scrolling (`smoke:steady-frames` caught 52 extra rasterizations). Revisit only with a shared font source cache.
- **A style table in the protocol** (the list has 7 distinct styles across 6,000 nodes; the document shrinks from 1.96 MB to 0.70 MB): parsing the smaller document and expanding the styles measured ~12.8 ms against ~10.1 ms for the plain document, and even a direct implementation would save ~3 ms. Not worth a protocol version.

## Implemented

- Stable IDs retain Taffy nodes and layout caches across updates and resizes.
- The native tree stores each node once, with child IDs instead of recursively duplicated subtrees.
- Property-only updates send only changed nodes across the bridge. Structural changes use a full replacement while preserving IDs/state.
- Layout, text and paint invalidation remain separate; hover and scrolling do not recalculate layout.
- Paint and hit testing discard subtrees outside the current clipping region.
- Local asset extraction is cached per process. No filesystem reads are required for those assets during subsequent tree updates.
- Decoded image cache entries are released when the corresponding image nodes leave the retained tree.
- On Windows, `renderer: "gpu"` uses the native D3D11/DXGI renderer by default: flip-model BGRA swapchain, grow-on-demand geometry buffers, Lyon tessellation, nested stencil clipping, bounded Swash glyph atlases, retained image resources, MSAA and direct DXGI presentation. If D3D11 initialization/recovery fails, Tarve falls back to Vello/WGPU over DX12.
- Renderer fallback order (one list in `native/src/renderer.rs`, `startup_attempts`/`recovery_attempts`, shared by startup and device-loss recovery): Windows `auto`/`gpu` tries D3D11 → Vello/DX12; Linux tries Vello over wgpu's default backends; with `WGPU_BACKEND` set only that Vello backend is tried. When every GPU attempt fails, `auto` (without `TARVE_RENDERER`) falls back to the CPU renderer, and `gpu` does so only when the adapter cannot run Vello. `cpu` never touches the GPU. A lost Vello device retries its own backend before the other one (Vulkan ↔ DX12). The error names every failed attempt in order.
- The legacy Windows Vello/WGPU path still requests wgpu's memory-oriented allocation strategy and uses one Vello shader-initialization thread. Defining `WGPU_BACKEND` explicitly selects this path for development/diagnostics.
- `createApp(App, { renderer: "cpu" })` selects a single-threaded `vello_cpu + softbuffer` path that shares the same tree/text/control paint traversal and supports captures, images, clipping and text. `"gpu"` explicitly selects GPU; `"auto"` keeps the GPU default and honors `TARVE_RENDERER` for development/CI overrides.
- Clean software redraws reuse retained softbuffer pixels when possible, avoiding another full-frame vello_cpu rasterization and RGBA flattening pass when content did not change.
- The native event loop sleeps when idle. Native events are queued FIFO; a Windows named pipe sends one wake signal when the queue transitions from empty to non-empty, then the Bun main runtime drains it with non-blocking FFI calls. There is no periodic bridge poll, dedicated Bun event Worker or cross-thread JS callback.

## Remaining work

Timed scrolling/transitions, complex input/overlays, sustained virtual-list interaction latency and multiple Windows/GPU configurations need their own measurements and regression gates before the overall production-readiness objective is complete.
