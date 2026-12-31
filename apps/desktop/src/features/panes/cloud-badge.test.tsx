import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { CloudMark, cloudWords } from "./cloud-badge";

test("each OneDrive state has its own mark and words (B-28)", () => {
  expect(cloudWords("onlineOnly")).toBe("Online only");
  expect(cloudWords("onThisPc")).toBe("On this PC");
  expect(cloudWords("alwaysKept")).toBe("Always kept on this device");
  const marks = (["onlineOnly", "onThisPc", "alwaysKept"] as const).map(
    (state) => renderToStaticMarkup(<CloudMark state={state} />),
  );
  expect(new Set(marks).size).toBe(3);
  // The words are read after the row's name, so the mark itself is skipped.
  for (const html of marks) expect(html).toContain('aria-hidden="true"');
  expect(marks[0]).toContain('title="Online only"');
  expect(marks[0]).toContain('data-cloud="onlineOnly"');
});
