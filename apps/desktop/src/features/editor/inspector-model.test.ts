import { expect, test } from "bun:test";
import { inspectorRows } from "./inspector-model";

test("the inspector's rows read as Part II lists them", () => {
  const rows = inspectorRows(
    {
      format: "gz",
      encodings: [
        ["UTF-8", 1],
        ["windows-1252", 0.5],
      ],
      topWords: [
        ["three", 3],
        ["two", 2],
      ],
      pgpArmor: true,
      protobuf: null,
      problems: [],
    },
    false,
  );
  expect(rows).toEqual([
    { label: "Format", value: "gz" },
    { label: "Encodings", value: "UTF-8 100%, windows-1252 50%" },
    { label: "Words", value: "three ×3, two ×2" },
    { label: "PGP armor", value: "Yes" },
    {
      label: "Protobuf",
      value:
        "No descriptors: Editor settings (Ctrl+,), Files, Protobuf descriptors",
    },
  ]);
});

test("what wasn't found says so", () => {
  const rows = inspectorRows(
    {
      format: null,
      encodings: [],
      topWords: [],
      pgpArmor: false,
      protobuf: null,
      problems: [],
    },
    true,
  );
  expect(rows.map((r) => r.value)).toEqual([
    "None that Files knows by its first bytes",
    "None reads it as text",
    "None",
    "No",
    "Not a message of the descriptors given",
  ]);
});
