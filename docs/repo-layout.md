# Layout do repositório e fronteiras

O repositório `omarcosr/tarve` guarda o pacote principal (`@tarve/core`). Projetos que **dependem** do core mas não fazem parte dele vivem em repositórios próprios (site, mídia) ou, por enquanto, ao lado dele (benchmarks, port em Go).

## Núcleo (o que é o produto)

| Pasta | Conteúdo |
| --- | --- |
| `native/` | Runtime Rust (Taffy, Parley, Vello), FFI e bridge |
| `packages/*` | Workspace Bun: `core`, `protocol`, `headless`, `test`, `mcp`, `router`, `svelte`, `react-icons`, `create-tarve`, `android-runtime`… |
| `plugins/*` | Plugins oficiais (npm `@tarve/plugin-<nome>`): `package.json` com o campo `tarve` (manifesto do plugin), `src/` (wrapper TS com `definePlugin`), `native/` (crate `cdylib` com `[workspace]` próprio, compilado por alvo), `test/`, `scripts/` (smokes), `examples/` e README |
| `scripts/` | Build, pacote, release, smokes e testes de integração (`scripts/assets/`: arquivos dos smokes) |
| `examples/` | Apps de exemplo usados pelos smokes (`setup:examples`) |
| `tests/` | Testes do repositório |
| `.github/workflows/ci.yml`, `macos.yml`, `android.yml`, `release.yml` | CI e release do core (`wasm.yml`: o build WebAssembly que `ci.yml` e `macos.yml` chamam) |

### Cenas 3D e canvas

| Arquivo | Conteúdo |
| --- | --- |
| `native/src/scene3d.rs` | `<scene>`: cenas renderizadas pelo Bevy (feature `scene3d`), no device wgpu do Vello e compostas no frame sem cópia; em D3D11/CPU, num device próprio com readback; recuperação de device perdido |
| `native/src/scene3d/world.rs` | O app Bevy de uma cena: entidades espelhando os nós, renderizadas numa textura do tamanho da caixa |
| `native/src/scene3d/props.rs` | Leitura do campo `scene3d` de um nó (câmera, luz, geometria, material, animação) |
| `native/src/scene3d/orbit.rs` | Câmera `orbit`: arrastar gira, roda aproxima, botão direito desloca |
| `native/src/scene3d/input.rs` | O que o mundo 3D lê de uma cena: uma cena que falhou tenta de novo só quando isso muda |
| `native/src/scene3d_off.rs` | `<scene>` numa biblioteca sem `scene3d`: cada cena reporta o erro |
| `native/src/canvas.rs` | `<canvas>`: bitmap `width`×`height`, lista binária de chamadas rasterizada uma vez por vello_cpu em qualquer renderer |
| `native/src/canvas/effects.rs` | Sombras e `filter` |
| `native/src/canvas/pattern.rs` | `createPattern` |
| `native/src/canvas/sampling.rs` | `imageSmoothingEnabled`/`imageSmoothingQuality` |
| `native/src/canvas/dashes.rs` | Tracejado como o canvas do Chromium (Skia) |
| `native/src/tree/canvas_nodes.rs` | Nós `<canvas>` e o bitmap de cada um |
| `native/src/tree/offscreen.rs` | `OffscreenCanvas` e `ImageBitmap` (exports `tarve_canvas_*`) |
| `native/src/tree/image_bitmaps.rs` | `toDataURL`, `toBlob`, `convertToBlob` e `createImageBitmap` |
| `packages/core/src/scene.ts` | `Scene`, `Group`, `Camera`, `Light`, `Mesh`, `Model`, `Instances` e a compilação para o campo `scene3d` |
| `packages/core/src/canvas.ts` | `CanvasRenderingContext2D`, `OffscreenCanvas`, `ImageBitmap`, `createImageBitmap` |
| `packages/core/src/canvas-path.ts` | `Path2D`, `isPointInPath`/`isPointInStroke` |
| `packages/core/src/canvas-engine.ts` | O que desenha bitmaps de `OffscreenCanvas`: a biblioteca nativa ou o runtime WebAssembly do `@tarve/headless` |

## Repositórios separados

| Repositório | Era | Como depende do core |
| --- | --- | --- |
| [`omarcosr/tarve-website`](https://github.com/omarcosr/tarve-website) | `website/` (+ `.github/workflows/website.yml`) | Lê `../packages/core/src` (extração de API, playground) e `../native` (build WebAssembly): clonar **dentro** de um checkout do core como `website/` (ignorado pelo `.gitignore` daqui). CI dele faz o mesmo com `omarcosr/tarve@main` em push, PR e uma vez por dia. |
| [`omarcosr/tarve-media`](https://github.com/omarcosr/tarve-media) | `media/` (`launch-video/`) | Nada. `examples/svelte/video.ts` toca o filme pela URL raw do repo (ou um arquivo passado na linha de comando). |

Os dois foram separados com `git subtree split` (histórico preservado: 49 e 5 commits).

### O que mudou no core com a separação

- `scripts/playground.test.ts` (renderiza os exemplos da documentação com os stubs do playground) foi para `tarve-website/scripts/playground.test.ts` (`bun run test:playground`). Ele testa os stubs do site contra o core; o site roda contra `tarve@main` diariamente, então uma mudança do core que quebre o playground aparece lá em até um dia, não no CI do core.
- `scripts/smoke-tray.tsx` usa `scripts/assets/tray-icon.png` (cópia de `website/public/previews/Icon.png`).
- **Release:** o job `site-deploy` de `release.yml` não constrói mais o site; ele dispara `deploy.yml` em `tarve-website` (`repository_dispatch` `tarve-release`, `client_payload.ref` = tag). Requer o segredo `WEBSITE_DISPATCH_TOKEN` aqui e, em `tarve-website`, o ambiente `site` com `CLOUDFLARE_API_TOKEN`/`CLOUDFLARE_ACCOUNT_ID`. Sem o token, o job avisa e o deploy é manual.

## Projetos satélites ainda neste repo

| Pasta | O que é | Depende do core por | Arquivos (git) |
| --- | --- | --- | ---: |
| `bench/frameworks/` | Benchmark entre frameworks (Electron, Tauri, Flutter, Dioxus, egui) | `@tarve/core` no app `tarve/` | ~81 (com `bench/render`) |
| `bench/render/` | Microbenchmarks de render/memória | importa `packages/core/src/*` por caminho relativo | (acima) |
| `go/` | Port em Go (`github.com/omarcosr/tarve/go`, purego) | carrega a biblioteca nativa (`TARVE_NATIVE`, ao lado do executável ou `native/bin/current.json`); `go/parity` e `go/bench` importam `packages/core/src` | ~57 |

## Fronteiras aplicadas hoje

- **CI:** `ci.yml` usa filtro `paths` que ignora `bench/**`, `go/**`, `docs/**` e `reports/**`. `macos.yml` e `android.yml` usam lista positiva de caminhos (`native/**`, `packages/core/**`…): só rodam quando muda o que eles compilam ou testam.
- **Release:** `release.yml` reaproveita os runtimes do CI do commit da tag. Se esse commit não teve CI (só mexeu em pastas ignoradas), o release dispara `ci.yml` na tag (`gh workflow run`, permissão `actions: write`) e espera ficar verde.
- **TypeScript:** `tsconfig.json` inclui apenas `packages` e `scripts`; `go/` e `bench/` não entram.
- **Workspace Bun:** `workspaces: ["packages/*", "plugins/*"]`.
- **Testes:** `bun run test` lista caminhos explícitos (`packages/core`, `packages/svelte`, `packages/mcp`, `packages/documents`); nada de `bench/` ou `go/`. `bun run test:plugins [nome…]` (`scripts/test-plugins.ts`) testa cada plugin de `plugins/`: a biblioteca que `tarve.native` declara para a máquina (`build:native`), os testes nativos (`test:native` do plugin, ou `cargo test` de `native/Cargo.toml`) e `bun test plugins/<nome>`. `bunfig.toml` ignora `work/`, `dist/` e `native/target/`.
- **Pacote npm:** `files` publica só `dist/npm`, `dist/types`, `native/{win32-x64,linux-x64}`, `README.md`, `CHANGELOG.md` e `LICENSE`; `bun run test:package-clean` verifica. Os runtimes Android (`native/android/<abi>/libtarve_native.so`) saem em `@tarve/android-runtime` (`packages/android-runtime`, dependência do `@tarve/core` na mesma versão), que `scripts/pack.ts` empacota junto: juntos passariam do limite de publicação do npm (`scripts/npm-tarball-limit.ts`).

## Plano para as próximas separações

| Repositório alvo | Pastas | Observações |
| --- | --- | --- |
| `omarcosr/tarve-go` | `go/` | Módulo Go muda de `github.com/omarcosr/tarve/go` para o novo caminho |
| `omarcosr/tarve-bench` | `bench/frameworks/`, `bench/render/` | Resultados e README do benchmark junto |

### Pré-requisitos

1. **Site sem caminhos relativos ao core** (para não exigir o clone aninhado): trocar a leitura de `packages/core/src` (extração de API, playground) e `native/` (WebAssembly) por `@tarve/core`/`@tarve/headless` publicados ou por artefatos da release (ex.: `api.json`, `.wasm`).
2. **Bench e Go sem caminhos relativos.** `bench/render/*`, `go/parity/*` e `go/bench/ts-bench.tsx` importam `../../packages/core/src/...`; trocar por `@tarve/core` (APIs internas como `compileTree`/`nativeShadow` precisam de um export interno estável, ex.: `@tarve/core-internal`).
3. **Biblioteca nativa para Go.** `go/tarve/locate.go` procura a biblioteca ao lado do executável (onde `tarve package` a põe) e `native/bin/current.json` subindo diretórios; no repo separado, baixar o runtime da release (ou exigir `TARVE_NATIVE`) e documentar.
4. **Histórico:** separar com `git subtree split --prefix=<pasta>` (ou `git filter-repo`) numa worktree — nunca no checkout compartilhado.
5. **Versões:** definir como site/Go/bench fixam a versão do core (tag ou faixa semver) e quem atualiza.

Qualquer mudança que crie um novo acoplamento entre o core e um satélite deve atualizar este documento.
