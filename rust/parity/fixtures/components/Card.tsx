import { Card, Column, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Card", {
  base: () => <Card><Text>body</Text></Card>,
  scenarios: {
    cards: () => <Column><Card title="Card" description="desc" footer={<Text>foot</Text>}><Text>body</Text></Card><Card gap={4} padding={8} style={{ background: "#fafafa" }}><Text>plain</Text></Card></Column>,
  },
});
