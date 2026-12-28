import { Questionnaire } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Questionnaire", {
  base: () => <Questionnaire current={0} values={{}} questions={[{ id: "one", title: "One", type: "text" }, { id: "two", title: "Two", type: "text" }, { id: "three", title: "Three", type: "text" }]} />,
  sweep: { samples: { current: 0 } },
  scenarios: {
    quiz: () => <Questionnaire id="quiz" current={1} values={{ name: "Ann", color: ["red"] }} questions={[{ id: "name", title: "Name", type: "text" }, { id: "color", title: "Colors", description: "Pick", type: "multiple", required: true, options: [{ value: "red", label: "Red" }, { value: "blue", label: "Blue" }] }]} />,
    single: () => <Questionnaire id="pick" current={0} values={{}} nextLabel="Next" previousLabel="Back" submitLabel="Done" questions={[{ id: "one", title: "One", type: "single", options: [{ value: "a", label: "A" }] }]} />,
  },
});
