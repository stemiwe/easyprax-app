import { describe, expect, it } from "vitest";
import { listLine, plainText, toHtml } from "./richtext";

describe("session note markup", () => {
  it("strips paired tags for previews and search", () => {
    expect(plainText("<b>fett</b> und <i><u>beides</u></i>\nZeile 2")).toBe("fett und beides\nZeile 2");
    expect(plainText("a < b <c> x")).toBe("a < b <c> x");
  });
  it("shows only the three tags as markup", () => {
    expect(toHtml("<b>x</b> <script>")).toBe("<b>x</b> &lt;script&gt;");
  });
  it("reads whole-line lists only", () => {
    expect(listLine("<ul><li>a</li><li><b>b</b></li></ul>")).toEqual({ tag: "ul", items: ["a", "<b>b</b>"] });
    expect(listLine("x <ul><li>a</li></ul>")).toBeNull();
    expect(listLine("<ul><li>a<ul><li>b</li></ul></li></ul>")).toBeNull();
    expect(listLine('<ul class="x"><li>a</li></ul>')).toBeNull();
  });
  it("lists: html, plain text", () => {
    expect(toHtml("v\n<ul><li>a &amp;</li></ul>\nn")).toBe("v<ul><li>a &amp;amp;</li></ul>n");
    expect(plainText("v\n<ul><li><b>a</b></li><li>b</li></ul>\n<ol><li>x</li><li>y</li></ol>")).toBe("v\n- a\n- b\n1. x\n2. y");
  });
});
