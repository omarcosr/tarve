import { Column, Pagination, signal } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Pagination", {
  // Page 5 of 10: an ellipsis on each side.
  base: () => <Pagination page={5} pageCount={10} />,
  sweep: { samples: { pageCount: 12 } },
  scenarios: {
    states: () => <Column><Pagination id="pages" page={5} pageCount={10} onPageChange={() => {}} siblingCount={2} /><Pagination page={1} pageCount={1} disabled /></Column>,
    pages: {
      render: () => {
        const page = signal(1);
        return <Pagination id="pg" page={page.value} pageCount={5} onPageChange={next => { page.value = next; }} />;
      },
      steps: [fire("pg-next", "onClick"), fire("pg-page-5", "onClick"), fire("pg-previous", "onClick")],
    },
  },
});
