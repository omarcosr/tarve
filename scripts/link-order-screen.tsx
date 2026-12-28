// The second screen scripts/link-order.ts runs up to its first frame, after examples/counter: an
// image, an input and a list, so that the link order holds what such screens run first.
import { join } from "node:path";
import { Column, Image, Input, Row, ScrollArea, Text, Window, render } from "@tarve/core";

const photo = join(import.meta.dirname, "../examples/assets/studio.png");
const rows = Array.from({ length: 30 }, (_, index) => index);
let name = "";

export function Screen() {
  return (
    <Window title="Screen" width={480} height={400}>
      <Column padding={20} gap={12}>
        <Row gap={12}>
          <Image src={photo} width={96} height={96} fit="cover" />
          <Input id="name" value={name} placeholder="Name" onChange={(next: string) => { name = next; }} />
        </Row>
        <ScrollArea style={{ height: 240 }}>
          <Column>{rows.map(index => <Text key={index}>row {index}</Text>)}</Column>
        </ScrollArea>
      </Column>
    </Window>
  );
}

await render(Screen);
