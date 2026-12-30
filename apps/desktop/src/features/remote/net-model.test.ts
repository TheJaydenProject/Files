import { expect, test } from "bun:test";
import {
  checkConnectForm,
  connectAddress,
  connectButtonText,
  duplicateNameMessage,
  firstFieldLabel,
  firstFieldPlaceholder,
} from "./net-model";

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
  expect(
    connectAddress({
      kind: "webdav",
      host: "https://dav.example.com/files",
      user: "me",
    }),
  ).toBe("https://dav.example.com/files");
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
