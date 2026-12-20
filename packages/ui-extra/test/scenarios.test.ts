import { afterEach, test } from "node:test";
import { cleanup } from "@tarve/test";
import { scenarios } from "./scenarios";

afterEach(cleanup);
for (const scenario of scenarios) test(scenario.name, scenario.run);
