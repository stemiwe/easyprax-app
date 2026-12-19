import { describe, expect, it } from "vitest";
import { filterClients } from "./clientsearch";

const c = (id: string, first_name: string, last_name: string, kuerzel: string) => ({ id, first_name, last_name, kuerzel });
const all = [c("1", "Vera", "Versuch", "VV"), c("2", "Jürgen", "Müller", "JM"), c("3", "Anna", "Bauer-Novak", "ABN"), c("4", "Max", "Kovera", "MK")];

describe("filterClients", () => {
  it("empty query keeps all", () => expect(filterClients(all, " ").length).toBe(4));
  it("first name, last name, Kürzel", () => {
    expect(filterClients(all, "vera").map((x) => x.id)).toEqual(["1", "4"]);
    expect(filterClients(all, "mül").map((x) => x.id)).toEqual(["2"]);
    expect(filterClients(all, "jm").map((x) => x.id)).toEqual(["2"]);
  });
  it("accents ignored, several words, double names", () => {
    expect(filterClients(all, "jurgen").map((x) => x.id)).toEqual(["2"]);
    expect(filterClients(all, "anna novak").map((x) => x.id)).toEqual(["3"]);
    expect(filterClients(all, "versuch x")).toEqual([]);
  });
});
