import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { CellView, TileName } from "./cell-view";
import { viewLayout } from "./views";

const noop = () => {};

test("the icon, tile and list views render the cursor's cell wherever it is", () => {
  // Review W10: as in the details view (B-13), aria-activedescendant named a cell that
  // wasn't rendered after End or PageDown past the cells on screen.
  for (const view of ["large", "tiles", "list"] as const) {
    const html = renderToStaticMarkup(
      <CellView
        view={view}
        layout={viewLayout(view, 100)}
        rows={1000}
        cursor={999}
        generation={1}
        rowAt={() => undefined}
        isFresh={() => true}
        fetchRows={noop}
        isFollowing={false}
        onPick={noop}
        onDragOut={noop}
        onOpen={noop}
        onShape={noop}
        folder={String.raw`C:\work`}
        thumbs={null}
        onPaneMenu={noop}
        onRowMenu={noop}
        renaming={null}
        onRenameDone={noop}
      />,
    );
    expect(html).toContain('aria-activedescendant="pane-row-999"');
    expect(html).toContain('id="pane-row-999"');
  }
});

test("a cloud file's mark stays outside the name that clips (13A fix X30)", () => {
  // A long name clips with an ellipsis in tiles, icons and List; the mark after it
  // must not clip with it.
  const name = "a very long name that the tile has to cut short.docx";
  const html = renderToStaticMarkup(
    <TileName name={name} git={null} cloud="onlineOnly" />,
  );
  expect(html).toMatch(
    /^<span class="pane-tile-line"><span class="pane-tile-name">a very long name that the tile has to cut short\.docx<\/span><span class="cloud-mark"/,
  );
  // No cloud: the name alone, in the same line.
  expect(
    renderToStaticMarkup(<TileName name="a.txt" git={null} cloud={null} />),
  ).toBe(
    '<span class="pane-tile-line"><span class="pane-tile-name">a.txt</span></span>',
  );
});
