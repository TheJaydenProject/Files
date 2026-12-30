import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { ConsentQuestion, consentQuestion } from "./consent-dialog";

test("the consent question names the PC and its fingerprint, as DESIGN 7.9 words it", () => {
  expect(consentQuestion("laptop", "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567")).toBe(
    "laptop (ABCD EFGH IJKL MNOP QRST UVWX YZ23 4567) wants to see and drive this PC.",
  );
});

test("the consent question offers Allow once, Always and Deny", () => {
  const html = renderToStaticMarkup(
    <ConsentQuestion
      question={{
        id: 3,
        name: "laptop",
        fingerprint: "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567",
      }}
      onAnswer={() => {}}
    />,
  );
  expect(html).toContain("wants to see and drive this PC.");
  for (const button of ["Allow once", "Always", "Deny"]) {
    expect(html).toContain(`>${button}</button>`);
  }
});
