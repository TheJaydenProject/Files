import {
  type BookControls,
  registerBookCommands,
} from "../features/books/book-commands";
import {
  type ByteControls,
  registerByteCommands,
} from "../features/editor/byte-commands";
import {
  type EditorControls,
  registerEditorCommands,
} from "../features/editor/editor-commands";
import {
  type JsonTreeControls,
  registerJsonTreeCommands,
} from "../features/editor/json-keys";
import {
  type LinkActions,
  registerLinkActions,
} from "../features/link/link-actions";
import {
  type LinkControls,
  registerLinkCommands,
} from "../features/link/link-commands";
import {
  type PdfControls,
  registerPdfCommands,
} from "../features/pdf/pdf-commands";
import {
  registerTerminalCommands,
  type TerminalControls,
} from "../features/terminal/terminal-commands";
import {
  registerViewerCommands,
  type ViewerControls,
} from "../features/viewer/viewer-commands";
import { type AppOpeners, registerAppCommands } from "./app-commands";
import {
  type ArchiveControls,
  registerArchiveCommands,
} from "./archive-commands";
import { type BinControls, registerBinCommands } from "./bin-commands";
import { type BooksControls, registerBooksCommands } from "./books-commands";
import {
  type CaptureControls,
  registerCaptureCommands,
} from "./capture-commands";
import {
  type ChecksumControls,
  registerChecksumCommands,
} from "./checksum-commands";
import { type CloudControls, registerCloudCommands } from "./cloud-commands";
import {
  type ColumnsControls,
  registerColumnsCommands,
} from "./columns-commands";
import {
  type CompareControls,
  registerCompareCommands,
} from "./compare-commands";
import { type FrameControls, registerFrameCommands } from "./frame-commands";
import { type GitControls, registerGitCommands } from "./git-commands";
import { type GroupControls, registerGroupCommands } from "./group-commands";
import { type MarksControls, registerMarksCommands } from "./marks-commands";
import { type PaneControls, registerNavCommands } from "./nav-commands";
import { type NotesControls, registerNotesCommands } from "./notes-commands";
import { type OpsControls, registerOpsCommands } from "./ops-commands";
import {
  type PaneViewControls,
  registerPaneCommands,
  type ViewControls,
} from "./pane-commands";
import { type PlacesControls, registerPlacesCommands } from "./places-commands";
import {
  type PreviewControls,
  registerPreviewCommands,
} from "./preview-commands";
import { type RemoteControls, registerRemoteCommands } from "./remote-commands";
import { type RenameControls, registerRenameCommands } from "./rename-commands";
import { registerSearchCommands, type SearchControls } from "./search-commands";
import { registerSelectCommands, type SelectControls } from "./select-commands";
import { registerSizesCommands, type SizesControls } from "./sizes-commands";
import { registerTabCommands } from "./tab-commands";
import { registerViewCommands, type ViewPaneControls } from "./view-commands";
import {
  registerWindowTabCommands,
  type WindowTabControls,
} from "./window-tab-commands";
import {
  registerWorkspaceCommands,
  type WorkspaceControls,
} from "./workspace-commands";

/** What every command group acts on; main.tsx gives the real ones. */
export interface AllControls {
  app: AppOpeners;
  pane: PaneControls;
  select: SelectControls;
  frame: FrameControls;
  workspaces: WorkspaceControls;
  cloud: CloudControls;
  paneView: PaneViewControls;
  viewPane: ViewPaneControls;
  columns: ColumnsControls;
  group: GroupControls;
  view: ViewControls;
  places: PlacesControls;
  windowTabs: WindowTabControls;
  ops: OpsControls;
  notes: NotesControls;
  checksums: ChecksumControls;
  preview: PreviewControls;
  viewer: ViewerControls;
  pdf: PdfControls;
  book: BookControls;
  books: BooksControls;
  marks: MarksControls;
  sizes: SizesControls;
  git: GitControls;
  search: SearchControls;
  archive: ArchiveControls;
  rename: RenameControls;
  bin: BinControls;
  compare: CompareControls;
  capture: CaptureControls;
  remote: RemoteControls;
  editor: EditorControls;
  jsonTree: JsonTreeControls;
  bytes: ByteControls;
  terminal: TerminalControls;
  link: LinkControls;
  linkActions: LinkActions;
}

/** The main window's whole registry, as the app and the parity suite build it. */
export function registerAllCommands(controls: AllControls): void {
  registerAppCommands(controls.app);
  registerNavCommands(controls.pane);
  registerSelectCommands(controls.select);
  registerFrameCommands(controls.frame);
  registerWorkspaceCommands(controls.workspaces);
  registerCloudCommands(controls.cloud);
  registerTabCommands(controls.frame);
  registerWindowTabCommands(controls.windowTabs);
  registerPaneCommands(controls.paneView, controls.view);
  registerViewCommands(controls.viewPane);
  registerColumnsCommands(controls.columns);
  registerGroupCommands(controls.group);
  registerPlacesCommands(controls.places);
  registerOpsCommands(controls.ops);
  registerNotesCommands(controls.notes);
  registerChecksumCommands(controls.checksums);
  registerPreviewCommands(controls.preview);
  registerViewerCommands(controls.viewer);
  registerPdfCommands(controls.pdf);
  registerBookCommands(controls.book);
  registerBooksCommands(controls.books);
  registerMarksCommands(controls.marks);
  registerSizesCommands(controls.sizes);
  registerGitCommands(controls.git);
  registerSearchCommands(controls.search);
  registerArchiveCommands(controls.archive);
  registerRenameCommands(controls.rename);
  registerBinCommands(controls.bin);
  registerCompareCommands(controls.compare);
  registerCaptureCommands(controls.capture);
  registerRemoteCommands(controls.remote);
  registerEditorCommands(controls.editor);
  registerJsonTreeCommands(controls.jsonTree);
  registerByteCommands(controls.bytes);
  registerTerminalCommands(controls.terminal);
  registerLinkCommands(controls.link);
  registerLinkActions(controls.linkActions);
}
