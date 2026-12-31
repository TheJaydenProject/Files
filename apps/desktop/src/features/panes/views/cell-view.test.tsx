import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { CellView } from "./cell-view";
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
