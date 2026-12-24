import { useEffect, useRef, useState } from "react";

interface AddressBarProps {
  address: string;
  isEditing: boolean;
  onEdit(): void;
  onSubmit(text: string): void;
  onCancel(): void;
}

/** The current folder; F4, Ctrl+L and Alt+D (Task 1.9) or a click turn it into a box. */
export function AddressBar({
  address,
  isEditing,
  onEdit,
  onSubmit,
  onCancel,
}: AddressBarProps) {
  if (!isEditing) {
    return (
      <button
        type="button"
        className="pane-address"
        onClick={onEdit}
        title="Edit the path (F4)"
      >
        {address}
      </button>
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
}: Omit<AddressBarProps, "isEditing" | "onEdit">) {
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
