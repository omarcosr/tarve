import { Command } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Command", {
  base: () => <Command id="cmd" query="" items={[{ value: "new", label: "New" }, { value: "open", label: "Open" }, { value: "save", label: "Save" }]} />,
  scenarios: {
    list: () => <Command id="cmd" query="" placeholder="Type a command" items={[{ value: "new", label: "New", group: "File", shortcut: "Ctrl+N" }, { value: "quit", label: "Quit" }]} />,
    filtered: () => <Command id="filtered" query="qu" emptyText="Nothing" items={[{ value: "new", label: "New" }, { value: "quit", label: "Quit" }]} />,
  },
});
