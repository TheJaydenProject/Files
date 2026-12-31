import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { ConsentQuestion } from "./consent-dialog";

const asked = (name: string) =>
  renderToStaticMarkup(
    <ConsentQuestion
      question={{
        id: 3,
        name,
        fingerprint: "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567",
      }}
      onAnswer={() => {}}
    />,
  );

test("the consent question names the PC and its fingerprint, as DESIGN 7.9 words it", () => {
  // The name set apart, so its own right-to-left text can't turn the question around
  // (K12).
  expect(asked("laptop")).toContain(
    "<bdi>laptop</bdi> (ABCD EFGH IJKL MNOP QRST UVWX YZ23 4567) wants to see and drive this PC.",
  );
});

test("the consent question offers Allow once, Always and Deny", () => {
  const html = asked("laptop");
  for (const button of ["Allow once", "Always", "Deny"]) {
    expect(html).toContain(`>${button}</button>`);
  }
});
