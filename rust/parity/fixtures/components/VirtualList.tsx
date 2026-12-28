import { Text, VirtualList } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("VirtualList", {
  base: () => <VirtualList id="vl" items={[0, 1, 2]} itemHeight={20} offset={0} onScroll={() => {}} renderItem={item => <Text>{item}</Text>} />,
  sweep: { skip: { keyForItem: "one key for every item would repeat; the rows scenario gives each its own" } },
  scenarios: {
    rows: () => <VirtualList id="vl" items={[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]} itemHeight={24} height={120} overscan={2} offset={48} onScroll={() => {}} renderItem={item => <Text>Row {item}</Text>} keyForItem={item => item} header={<Text>Header</Text>} headerHeight={24}
      itemFocusId={item => "row-" + item} typeAheadLabel={item => "Row " + item} />,
  },
});
