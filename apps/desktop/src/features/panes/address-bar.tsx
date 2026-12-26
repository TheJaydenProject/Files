import { useEffect, useRef, useState } from "react";
import { Breadcrumbs } from "./breadcrumbs";

interface AddressBarProps {
  address: string;
  isEditing: boolean;
  onEdit(): void;
  onSubmit(text: string): void;
  onCancel(): void;
  /** A crumb was clicked: open its folder in this pane. */
  onGo(address: string): void;
  /** Opens the crumb menu for `address` at (x, y). */
  onCrumbMenu(address: string, x: number, y: number): void;
}

/**
 * The current folder as breadcrumbs; F4, Ctrl+L and Alt+D (Task 1.9) or a click beside
 * the crumbs turn it into a box.
 */
export function AddressBar({
  address,
  isEditing,
  onEdit,
  onSubmit,
  onCancel,
  onGo,
  onCrumbMenu,
}: AddressBarProps) {
  if (!isEditing) {
    return (
      <Breadcrumbs
        address={address}
        onGo={onGo}
        onMenu={onCrumbMenu}
        onEdit={onEdit}
      />
    );
  }
  // Mounted fresh on every edit, so it starts from the current address, all selected.
  return (
    <PathInput address={address} onSubmit={onSubmit} onCancel={onCancel} />
  );
}

function PathInput({
  address,
  onSubmit,
  onCancel,
}: Pick<AddressBarProps, "address" | "onSubmit" | "onCancel">) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [text, setText] = useState(address);

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, []);

  return (
    <input
      ref={inputRef}
      className="pane-address pane-address-input"
      aria-label="Path"
      value={text}
      spellCheck={false}
      autoComplete="off"
      onChange={(e) => setText(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          onSubmit(text);
        } else if (e.key === "Escape") {
          e.preventDefault();
          onCancel();
        }
      }}
      onBlur={onCancel}
    />
  );
}
