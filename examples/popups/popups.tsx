import { Button, Column, DropdownMenu, Popover, Row, Select, Text, TitleBar, Tooltip, Window, createApp } from "@tarve/core";

// Popups that reach past a small window, as system menus do (Windows, D3D11 renderer).
// The window is deliberately tiny: the Select's 30 options, the menu and the popover
// open beyond its edges instead of flipping and scrolling inside it.
const options = Array.from({ length: 30 }, (_, i) => ({ value: `item-${i + 1}`, label: `Opção ${i + 1}` }));
const menuItems = [
  { value: "new", label: "Novo", shortcut: "Ctrl+N" },
  { value: "open", label: "Abrir…", shortcut: "Ctrl+O" },
  { value: "save", label: "Salvar", shortcut: "Ctrl+S" },
  { value: "export", label: "Exportar como PDF" },
  { value: "print", label: "Imprimir…", shortcut: "Ctrl+P" },
  { value: "close", label: "Fechar janela", shortcut: "Ctrl+W" },
];

let selected: string | undefined;
let menuOpen = false;
let popoverOpen = false;
let status = "Abra um popup: ele passa da borda da janela.";

function Popups() {
  return (
    <Window title="Popups fora da janela" width={420} height={200} minWidth={360} minHeight={160}>
      <TitleBar title="Popups fora da janela" />
      <Column padding={16} gap={12} flex={1} justify="end">
        <Text size={13}>{status}</Text>
        <Row gap={8} align="center">
          <Select
            id="long-select"
            value={selected}
            options={options}
            placeholder="Escolha (30 opções)"
            onValueChange={(value) => {
              selected = value;
              status = `Selecionado: ${value}`;
            }}
            style={{ width: 170 }}
          />
          <DropdownMenu
            id="file-menu"
            open={menuOpen}
            trigger={<Button variant="outline">Arquivo</Button>}
            items={menuItems}
            onOpenChange={(open) => (menuOpen = open)}
            onSelect={(value) => (status = `Menu: ${value}`)}
          />
          <Popover
            id="info-popover"
            open={popoverOpen}
            side="right"
            trigger={<Button variant="outline">Info</Button>}
            onOpenChange={(open) => (popoverOpen = open)}
            contentStyle={{ width: 260, padding: 12 }}
          >
            <Column gap={6}>
              <Text weight={600}>Popover à direita</Text>
              <Text size={13}>Este painel abre além da borda direita da janela, sem ser cortado.</Text>
            </Column>
          </Popover>
          <Tooltip id="hint" side="bottom" trigger={<Text size={13}>?</Text>} content="Tooltip abaixo da janela" />
        </Row>
      </Column>
    </Window>
  );
}

const app = createApp(Popups, { renderer: "gpu" });
await app.ready;
await app.closed;
