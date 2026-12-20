# Inspetor visual (DevTools) — relatório

## Resumo

`tarve dev --inspect` (ou `createApp(view, { dev: { inspector: true } })`, ou `TARVE_INSPECTOR=1`) abre uma
**segunda janela Tarve do mesmo app nativo** (via `app.openWindow`, o mesmo mecanismo de `examples/windows`)
com o inspetor: árvore viva de componentes + nós nativos, props/estilo do nó selecionado, caixa de layout
calculada pelo nativo, modo *picker* que destaca o nó sob o ponteiro na janela do app, contagem de renders
por componente e log de eventos, edição de estilo ao vivo e overlays de box model / flex / grid sobre o nó
inspecionado. Tudo em TypeScript, exceto a primitiva nativa `layout` com `detail` (ver abaixo).

## Como funciona

| Peça | Arquivo | O quê |
| --- | --- | --- |
| Gancho no reconciler | `packages/core/src/reconciler.ts` | `setComponentTrace()` + `ComponentTrace`: quando instalado, cada componente-função é compilado dentro do trace (`visitComponent` extraído, sem mudança de comportamento; sem trace o caminho é o mesmo de antes). |
| Trace de componentes | `packages/core/src/devtools/trace.ts` | `ComponentTracer`: árvore de *frames* (nome, path, props, nós nativos retornados, filhos) e `renders` por chave estável `path|Nome`. Um `memo()` reaproveitado (o reconciler devolve o mesmo array de resultado) **não** conta render e mantém os componentes internos registrados da vez anterior. Componentes desmontados saem da contagem. |
| Serialização/seleção | `packages/core/src/devtools/tree.ts` | `buildInspectorTree` junta nós nativos do `CompiledTree` e frames (estilo React DevTools; fragmentos agrupados uma vez), `indexTree`, `ancestorKeys` (revelar nó), `expandToDepth`, `flattenTree` (linhas visíveis com limite), `stepSelection`, `hitTest` (nó mais interno sob o ponto; respeita ordem de pintura, `portal`, `zIndex`, recorte de `scroll`/`overflow`), `describeValue` (funções, VNodes, ciclos e profundidade resumidos). |
| Controlador | `packages/core/src/devtools/inspector.ts` | `createInspector(app)`: envolve o compile do app, decora a árvore compilada com o overlay, assina `app.onEvent` para o log, abre a janela quando o app fica pronto. |
| UI | `packages/core/src/devtools/view.ts` | Janela escura: toolbar (Pick node / Expand all / Collapse / resumo), árvore à esquerda (×N = renders), detalhes (props, layout com diagrama do box model, interruptores dos overlays, estilo autoral e resolvido editável, campos do nó) e log de eventos à direita. |
| Edição de estilo | `packages/core/src/devtools/style-edit.ts` | `parseStyleValue` (JSON, objeto JS simples ou texto), `styleEditError` (chave/valor que o nativo não leria: o que o reconciler e o compilador de estilo produzem, conferido com os tipos do esquema gerado), `resolveStyleEdits` / `applyStyleEdits` (copia os nós editados da árvore compilada, nunca muta os compilados), `styleCode` ("Copy as code": `style={…}` autoral com as edições, sem o que mais escreveria as mesmas chaves nativas). |
| Overlays | `packages/core/src/devtools/overlay.ts` | `overlayNodes`: margem/borda/padding/conteúdo com tamanhos, linhas flex (`flexLines`, a partir das caixas dos itens) e espaços entre itens, trilhas/gaps/números de linha/áreas de grid; nós absolutos com `pointerEvents: "none"` no overlay do inspetor. |
| Primitiva nativa | `native/src/tree.rs`, `native/vendor/taffy` | `layout` com `detail: true` responde `LayoutBox.detail` (`layout_details`: margin/border/padding do taffy; `grid_tracks`: o taffy relayouta só aquele grid com um gancho que grava as trilhas e as áreas dos itens, sem mover nada). Sem `detail` o caminho é o de antes. |
| Integração | `packages/core/src/app.ts` | `AppOptions.dev?: boolean \| DevOptions` (`{ inspector?: boolean }`); no `compileView` o compile principal passa por `inspector.compile()` e depois `inspector.decorate(tree)`. Janelas abertas com `openWindow` nunca ganham inspetor próprio. |
| CLI | `packages/core/cli.ts` | `--inspect` em `run`/`dev` define `TARVE_INSPECTOR=1` (vale para Bun e Node). Era `TARVE_INSPECT=1`, que colidia com a automação (`TARVE_INSPECT=<arquivo>` grava a árvore e fecha o app); ver [runtimes-parity.md](runtimes-parity.md). |

### Layout calculado
Usa apenas requisições já existentes no protocolo: `layout` (síncrona, `app.layout([id])` → `LayoutBox`
com border box e conteúdo) para o nó selecionado; se a bridge não responde síncrono, cai para as caixas do
snapshot `inspect` (`NodeSnapshot.x/y/width/height`). O picker usa as caixas do `inspect`, relidas ao entrar
no modo, ao selecionar, após renders do app e a cada ~300 ms de movimento do ponteiro.

### Edição de estilo e overlays
Ao selecionar um nó nativo, o inspetor pede `layout` com `detail` para ele e seus filhos (só o inspetor pede;
o app sem inspetor nunca manda `detail`). Edições ficam em `state.edits` (por id) e entram em cada render do
app em `decorate` via `applyStyleEdits`, dobradas e resolvidas como o mesmo valor no código (unidades de
viewport para o tamanho da janela, que volta a renderizar ao redimensionar; chaves lógicas dos estados; tokens
do tema, cores CSS, gradientes, sombras, transforms, filtros); revert as tira e o próximo render volta ao
estilo do código. Uma edição substitui todas as chaves nativas que escreve (`background` também as camadas
de `backgroundLayers`; `backdropBlur`/`backdropFilter` o `glass`; `filter: "none"` tira o filtro). Um valor é
recusado (`editStyle` → false, `state.editError`) quando o compilador o rejeita ou quando o que ele produz o
nativo ignoraria: forma que o nativo não lê para a chave (`STYLE_KEY_KINDS` gerado do esquema, e as formas de
cada chave `mixed`), token de tema desconhecido (`var(--nope)`), estado (`hover`…) que não é objeto ou que
define chave que o nativo não aplica em estados, membro de tipo errado (sombra sem cor, transform com string).
A mensagem é sempre a do verificador, nunca o texto de erro do motor JS (difere entre Bun, Node e txiki).
Nada é salvo: "Copy as code" só escreve no clipboard, e o código copiado compila para o que o app mostra: a
edição tira o que mais escreve as mesmas chaves nativas, inclusive nas variantes (`last`, `dark`, `md`…, mesmo
as que não valem agora), e as chaves lógicas que caem nela; editar `backgroundLayers` deixa de uma lista em
`background` só a última camada.
Os overlays são filhos do nó `__tarve-inspector-*` (absoluto, acima de tudo, `aria.hidden`: leitores de tela
não os leem), recalculados após cada render do app e cada `refreshDetail`.

### Picker / destaque
Sem mudança nativa: o inspetor injeta como último filho da raiz do app um nó `__tarve-inspector-*`
absoluto (`inset 0`, `zIndex` alto). Fora do picker é uma `view` com `pointerEvents: "none"` contendo só o
retângulo de destaque (borda azul + rótulo `tipo #id L×A`). No picker vira um `pressable` transparente com
`reportPointer` (eventos `pointerMove` com posição) e `onClick` — captura o clique (o app não recebe) e
seleciona o nó sob o ponteiro. Passar o mouse numa linha da árvore também destaca o nó no app. Os nós do
overlay ficam fora da árvore mostrada e do log de eventos.

### Contagem de renders
Conta cada compilação real do componente desde que o inspetor abriu (montagem = 1). Renders disparados pelo
próprio inspetor (mover o destaque, entrar/sair do picker, o clique do picker) são compilados em modo
"quieto" e não contam.

## Testes

- `packages/core/src/devtools/devtools.test.tsx` (11 testes, headless com bridge falsa): árvore
  componentes+nós e fragmentos, contagem com `memo` reaproveitado e renders quietos, remoção de desmontados,
  nomes (`displayName`/anônimo), flatten/limite, revelar ancestrais e navegação, hit test (recorte/ordem/skip),
  `describeValue`, janela do inspetor via `openWindow` com contagens e log, picker (camada de captura, destaque,
  seleção ao clicar, saída do modo), regressão de ids, e `dev: false`/janelas-filhas sem inspetor.
- `scripts/smoke-inspector.ts` (janela real; chamado por `scripts/smoke-devtools.ts` num processo próprio,
  pois só um app nativo por processo): janela do inspetor abre, mostra `<Counter>` com `×N` e `click #bump`;
  picker adiciona a captura, destaque cobre o botão, clique não chega ao app e seleciona `h:bump` com caixa de
  layout. Gera `work/devtools-inspector.png` e `work/devtools-inspector-app.png`.
- Resultados: `bun test packages/core/src` → 0 falhas (incl. app/reconciler/memo/windows);
  `bun scripts/smoke-devtools.ts` → PASS (inclui o inspetor).
  `bun test packages/core` completo: 2 falhas em testes de targets (`public build targets…`, `npm package
  includes every supported native target directory`) vindas do trabalho paralelo de darwin (bg-6), não deste.
  `bun run check`: meus arquivos passam no tsc; no momento da última execução falhava apenas em
  `packages/create-tarve/create-tarve.test.ts` (pacote novo, não rastreado, de outra aba).

## Limitações / próximos passos

- Só componentes-função chamados via JSX (`<Comp/>`/`jsx(Comp)`) aparecem; componentes chamados como função
  (`Column({...})`) viram só nós nativos. `memo(X)` aparece como `memo(X)` envolvendo o que X retornou
  (o reconciler chama a função interna diretamente). Componentes que retornam `null` não aparecem.
- Vários `update()` na mesma tarefa são um render só (é o comportamento real do app). Um render do app que
  coincida no mesmo microtask com um render do inspetor não é contado.
- O hit test usa as caixas do snapshot: ignora `transform`/rotação e raio de borda; nós dentro de listas
  virtuais só existem quando montados.
- Só inspeciona a janela principal; janelas de `openWindow` não têm inspetor (seria preciso um seletor de
  janela). Edita estilo, não props; sem busca na árvore, sem atalhos de teclado (há `stepSelection`
  pronto para isso).
- Overlays: as caixas vêm do snapshot (`inspect`), sem `transform`; linhas flex são inferidas das caixas
  dos itens; grids com subgrid/masonry não existem no taffy. Apps Go não têm inspetor (o trace de
  componentes é do reconciler TypeScript).
- Árvore limitada a 600 linhas visíveis (colapsar para ver o resto); log guarda 300 eventos (`frame` e
  respostas de requisições são omitidos).
- O inspetor e o controle remoto carregam no primeiro uso (`devtools/load.ts`): `createApp` só chama
  `loadDevtools()` com o inspetor pedido ou `TARVE_CONTROL` definido. Os módulos de `devtools/` pegam o core
  de `devtools/core.ts` (preenchido por `load.ts` com `devtools/kit.ts`), nunca dos módulos do core: um
  `require` preguiçoso faria o esbuild e o `Bun.build` embrulharem em inicialização preguiçosa tudo o que eles
  importam (82 módulos do core). Nos bundles do Node, txiki e Android, e no executável Bun feito com o pacote
  npm (`dist/npm`, sem `src/index.ts`), o código fica no bundle, embrulhado e sem rodar na partida; só o
  executável Bun feito de um checkout do repositório (`bun-prebundle.ts`) os põe num arquivo à parte,
  embutido, lido e avaliado no primeiro uso: o bundle do app mínimo foi de 516 KB para 466 KB (pré-wave 4:
  478 KB). `bun-prebundle.test.ts` falha se esse bundle voltar a conter código do devtools, e
  `node-dev.test.ts` se o bundle do Node avaliar um módulo do devtools na partida.
- Editar `textDirection` ao vivo não refaz as chaves lógicas nem as variantes `rtl`/`ltr` (dobradas ao
  compilar); o código copiado, sim, as resolve com a nova direção. Edições num contêiner não chegam ao texto
  dos filhos pelas fontes herdadas que o reconciler grava em cada nó de texto.
