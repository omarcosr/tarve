import { describe, expect, test } from "bun:test";
import { NPM_TARBALL_LIMIT, npmLimitFailures } from "./npm-tarball-limit";

describe("npm publish limit", () => {
  test("a tarball that reaches the limit fails, one under it passes", () => {
    expect(npmLimitFailures([{ name: "under.tgz", bytes: NPM_TARBALL_LIMIT - 1 }])).toEqual([]);
    const failures = npmLimitFailures([{ name: "under.tgz", bytes: 1 }, { name: "at.tgz", bytes: NPM_TARBALL_LIMIT }, { name: "over.tgz", bytes: NPM_TARBALL_LIMIT + 1 }]);
    expect(failures).toHaveLength(2);
    expect(failures[0]).toStartWith(`at.tgz is ${NPM_TARBALL_LIMIT} bytes`);
    expect(failures[1]).toStartWith(`over.tgz is ${NPM_TARBALL_LIMIT + 1} bytes`);
  });

  test("holds back every tarball size npm is reported to have refused with E413", () => {
    const refused = [{ name: "porchlight-0.2.0.tgz", bytes: 186_100_000 }, { name: "omniroute-3.8.54.tgz", bytes: 206_100_000 }, { name: "tarve-core-0.17.0.tgz", bytes: 213_000_000 }];
    expect(npmLimitFailures(refused)).toHaveLength(refused.length);
  });
});
