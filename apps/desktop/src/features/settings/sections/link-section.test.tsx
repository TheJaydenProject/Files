import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import type {
  Config_Serialize,
  LinkIdentityDto,
  LinkPeerDto,
} from "../../../bindings";
import { LinkSection } from "./link-section";

const CONFIG = {
  link: {
    serve: false,
    relay: "",
    take_over: false,
    second: false,
    mark: false,
  },
  blank: { while_viewing: true, ignore_input: false },
  awake: { hours: 0, with_server: false },
} as unknown as Config_Serialize;

const IDENTITY: LinkIdentityDto = {
  fingerprint: "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567",
  id: "abcdefghijklmnop",
  keyPath: "C:\\Users\\me\\.files\\link.key",
};

const OFFICE: LinkPeerDto = {
  id: "qrstuvwxyz234567",
  name: "office-pc",
  fingerprint: "QRSTUVWXYZ234567ABCDEFGHIJKLMNOP",
  always: true,
  lastSeenMs: null,
};

const render = (
  identity: LinkIdentityDto | null,
  problem: string | null,
  peers: LinkPeerDto[] = [],
) =>
  renderToStaticMarkup(
    <LinkSection
      config={CONFIG}
      isShown={() => true}
      save={() => {}}
      saveError={null}
      identity={identity}
      identityProblem={problem}
      peers={peers}
      onForget={() => {}}
    />,
  );

test("Settings, Link lists the PCs allowed without asking, each with Forget", () => {
  const html = render(IDENTITY, null, [OFFICE]);
  expect(html).toContain("office-pc");
  expect(html).toContain("QRST UVWX YZ23 4567 ABCD EFGH IJKL MNOP");
  expect(html).toContain("Forget");
  expect(render(IDENTITY, null, [])).toContain(
    "No PC sees and drives this one without asking.",
  );
});

test("Settings, Link shows this PC's fingerprint and Part II's blanking switches", () => {
  const html = render(IDENTITY, null);
  // Grouped in fours so it reads aloud and compares at a glance.
  expect(html).toContain("ABCD EFGH IJKL MNOP QRST UVWX YZ23 4567");
  expect(html).toContain("abcdefghijklmnop");
  expect(html).toContain("link.key");
  expect(html).toContain("Blank while someone is viewing");
  expect(html).toContain("keyboard and mouse");
  expect(html).toContain("Also ignore this PC");
});

test("Settings, Link has server mode with its firewall warning, the relay and take over", () => {
  const html = render(IDENTITY, null);
  expect(html).toContain("Server mode");
  expect(html).toContain("Windows Firewall may ask the first time.");
  expect(html).toContain("Relay");
  expect(html).toContain("wss://relay.example.net");
  expect(html).toContain("Let viewers drive this PC");
  // Part II's second pointer and marks are settings Files keeps but can't do yet.
  expect(html).toContain("Show the viewer&#x27;s pointer as a second cursor");
  expect(html).toContain("Not in Files yet");
});

test("Settings, Link sets how long the tray's Keep awake lasts, and keeping awake with server mode", () => {
  const html = render(IDENTITY, null);
  expect(html).toContain("Keep awake lasts");
  expect(html).toContain('max="168"');
  expect(html).toContain("0: until turned off");
  expect(html).toContain("Keep this PC awake while server mode is on");
});

test("Settings, Link says why the key couldn't be read", () => {
  const html = render(null, "link.key is damaged");
  expect(html).toContain("link.key is damaged");
});

test("Settings, Link tells how to open this PC by name with its key checked (K1)", () => {
  const html = renderToStaticMarkup(
    <LinkSection
      config={CONFIG}
      isShown={() => true}
      save={() => {}}
      saveError={null}
      identity={IDENTITY}
      identityProblem={null}
      peers={[]}
      onForget={() => {}}
      status={{
        serving: true,
        problem: null,
        name: "STUDY-PC",
        port: 47770,
        relay: null,
        online: [],
        viewedBy: null,
      }}
    />,
  );
  expect(html).toContain(
    'Another PC on your network opens this one as <span class="settings-path">abcdefghijklmnop@STUDY-PC</span>',
  );
});

test("Settings, Link says Ctrl+Alt+Del gives this PC back (K3)", () => {
  expect(render(IDENTITY, null)).toContain(
    "Ctrl+Alt+Del, then Cancel, gives this PC back its screen and keyboard for the rest of the session.",
  );
});

test("Settings, Link sets each allowed PC's own name apart (K12)", () => {
  expect(render(IDENTITY, null, [OFFICE])).toContain("<bdi>office-pc</bdi>");
});

test("Settings, Link sets the viewing PC's own name apart too (R5)", () => {
  const html = renderToStaticMarkup(
    <LinkSection
      config={CONFIG}
      isShown={() => true}
      save={() => {}}
      saveError={null}
      identity={IDENTITY}
      identityProblem={null}
      peers={[]}
      onForget={() => {}}
      status={{
        serving: true,
        problem: null,
        name: "STUDY-PC",
        port: 47770,
        relay: null,
        online: [],
        viewedBy: "laptop",
      }}
    />,
  );
  expect(html).toContain("Being viewed by <bdi>laptop</bdi>.");
});
