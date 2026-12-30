import { expect, test } from "bun:test";
import {
  asksUser,
  cacheAge,
  cacheReport,
  checkConnectForm,
  connectAddress,
  connectButtonText,
  duplicateNameMessage,
  firstFieldLabel,
  firstFieldPlaceholder,
  hostKeyChange,
  isRemoteAddress,
  LINK_RELAY_HELP,
  LINK_RELAY_PLACEHOLDER,
  sshHostPort,
} from "./net-model";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

test("cache_age_text: how old the listing a pane shows is", () => {
  const now = 1_000 * DAY;
  expect(cacheAge(now - 3 * DAY, now)).toBe("Cached 3 days ago");
  expect(cacheAge(now - DAY - HOUR, now)).toBe("Cached 1 day ago");
  expect(cacheAge(now - 5 * HOUR, now)).toBe("Cached 5 hours ago");
  expect(cacheAge(now - HOUR, now)).toBe("Cached 1 hour ago");
  expect(cacheAge(now - 2 * MINUTE, now)).toBe("Cached 2 minutes ago");
  expect(cacheAge(now - 20_000, now)).toBe("Cached just now");
  // A clock that moved back reads as just now, never as the future.
  expect(cacheAge(now + DAY, now)).toBe("Cached just now");
});

test("the Cache dialog reports the last cleanup in Part II's shape", () => {
  const now = 1_000 * DAY;
  expect(cacheReport(null, now)).toBe("Not run yet.");
  expect(
    cacheReport(
      {
        atMs: now - 2 * MINUTE,
        removed: 3,
        bytes: 1_258_291,
        nextMs: now + 3 * MINUTE,
      },
      now,
    ),
  ).toBe("Last 2 minutes ago, removed 3 files (1.20 MB). Next in 3 minutes.");
  expect(
    cacheReport(
      { atMs: now - 10_000, removed: 1, bytes: 10, nextMs: now + 20_000 },
      now,
    ),
  ).toBe("Last just now, removed 1 file (10 bytes). Next in under a minute.");
});

test("remote addresses are told from local ones", () => {
  expect(isRemoteAddress("ssh://me@box.lan/srv")).toBe(true);
  expect(isRemoteAddress("SSH://box")).toBe(true);
  expect(isRemoteAddress("C:\\Users")).toBe(false);
  expect(isRemoteAddress("\\\\nas\\share")).toBe(false);
  // WebDAV places are plain https:// and http:// addresses.
  expect(isRemoteAddress("https://dav.example.com/files")).toBe(true);
  expect(isRemoteAddress("HTTP://127.0.0.1:8080/")).toBe(true);
});

test("a changed host key's error gives both keys; other errors give nothing", () => {
  expect(
    hostKeyChange({
      code: "access_denied",
      message: "The host key of box.lan changed, so Files didn't connect.",
      detail:
        "Old key: ssh-ed25519 SHA256:old\nNew key: ecdsa-sha2-nistp256 SHA256:new",
    }),
  ).toEqual({
    oldKey: "ssh-ed25519 SHA256:old",
    newKey: "ecdsa-sha2-nistp256 SHA256:new",
  });
  expect(
    hostKeyChange({ code: "access_denied", message: "No.", detail: null }),
  ).toBe(null);
  expect(
    hostKeyChange({
      code: "remote_down",
      message: "x",
      detail: "Old key: a\nNew key: b",
    }),
  ).toBe(null);
});

test("an ssh address names the server whose key Files keeps", () => {
  expect(sshHostPort("ssh://me@Box.LAN:2222/srv")).toEqual({
    host: "box.lan",
    port: 2222,
  });
  expect(sshHostPort("ssh://box.lan")).toEqual({ host: "box.lan", port: 22 });
  expect(sshHostPort("ssh://[::1]:2200/x")).toEqual({
    host: "::1",
    port: 2200,
  });
  expect(sshHostPort("https://h/")).toBe(null);
});

test("the first field's label changes with the kind", () => {
  expect(firstFieldLabel("ssh")).toBe("Host");
  expect(firstFieldLabel("webdav")).toBe("Address");
  expect(firstFieldLabel("smb")).toBe("Address");
  expect(firstFieldLabel("link")).toBe("Id");
  expect(firstFieldPlaceholder("link")).toBe("Pick above or type");
});

test("the button connects, or opens a Link PC, and says when it saves", () => {
  expect(connectButtonText("ssh", false)).toBe("Connect");
  expect(connectButtonText("webdav", true)).toBe("Save and connect");
  expect(connectButtonText("link", false)).toBe("Open");
  expect(connectButtonText("link", true)).toBe("Save and open");
});

test("a Link PC's relay row says what the relay does, with a wss:// example", () => {
  // Part II: "... connects PCs of one account. End-to-end encrypted."
  expect(LINK_RELAY_HELP).toMatch(
    /connects PCs of one account\. End-to-end encrypted\.$/,
  );
  expect(LINK_RELAY_PLACEHOLDER).toBe("wss://relay.example.net");
  // A Link PC asks for no user.
  expect(asksUser("link")).toBe(false);
  expect(asksUser("ssh")).toBe(true);
});

test("a second connection of one name is refused in Part II's words", () => {
  expect(duplicateNameMessage("home")).toBe(
    'A connection named "home" is already there.',
  );
});

test("each kind's form becomes the address a pane opens", () => {
  // No folder: the home folder, which the server names once connected.
  expect(
    connectAddress({ kind: "ssh", host: "server.example.com", user: "me" }),
  ).toBe("ssh://me@server.example.com");
  expect(
    connectAddress({ kind: "ssh", host: " 10.0.0.2 ", user: "", port: 2222 }),
  ).toBe("ssh://10.0.0.2:2222");
  // The user goes into a WebDAV address, so the pane knows who signs in; a port too.
  expect(
    connectAddress({
      kind: "webdav",
      host: "https://dav.example.com/files",
      user: "me",
    }),
  ).toBe("https://me@dav.example.com/files");
  expect(
    connectAddress({
      kind: "webdav",
      host: " http://dav.example.com ",
      user: "",
      port: 8080,
    }),
  ).toBe("http://dav.example.com:8080");
  // A user already in the address stays as typed.
  expect(
    connectAddress({
      kind: "webdav",
      host: "https://you@dav.example.com/x",
      user: "me",
    }),
  ).toBe("https://you@dav.example.com/x");
  expect(
    connectAddress({ kind: "smb", host: "smb://nas/media", user: "" }),
  ).toBe("\\\\nas\\media");
  expect(
    connectAddress({ kind: "smb", host: "\\\\nas\\media", user: "" }),
  ).toBe("\\\\nas\\media");
  expect(connectAddress({ kind: "smb", host: "nas", user: "" })).toBe(
    "\\\\nas",
  );
});

test("the form says what is wrong before anything connects", () => {
  const saved = [{ name: "home" }];
  expect(
    checkConnectForm(
      { kind: "ssh", host: "", user: "", name: "" },
      saved,
      false,
    ),
  ).toBe("Type a host.");
  expect(
    checkConnectForm(
      { kind: "ssh", host: "server example", user: "", name: "" },
      saved,
      false,
    ),
  ).toBe("A host is a name or address with no spaces.");
  expect(
    checkConnectForm(
      { kind: "webdav", host: "dav.example.com", user: "", name: "" },
      saved,
      false,
    ),
  ).toBe("A WebDAV address begins https:// or http://.");
  expect(
    checkConnectForm(
      { kind: "smb", host: "", user: "", name: "" },
      saved,
      false,
    ),
  ).toBe("Type an address.");
  // Saving needs a name no other connection has, ignoring case.
  expect(
    checkConnectForm(
      { kind: "ssh", host: "h", user: "", name: "HOME" },
      saved,
      true,
    ),
  ).toBe('A connection named "HOME" is already there.');
  expect(
    checkConnectForm(
      { kind: "ssh", host: "h", user: "", name: "" },
      saved,
      true,
    ),
  ).toBe("Give it a name to save it.");
  expect(
    checkConnectForm(
      { kind: "ssh", host: "h", user: "me", name: "" },
      saved,
      false,
    ),
  ).toBe(null);
});
