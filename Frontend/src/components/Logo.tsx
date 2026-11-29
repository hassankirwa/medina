import clsx from "clsx";

/** The Medina Remedies logo. A PNG until the SVG trace lands (task F0.7). */
export function Logo({ className }: { className?: string }) {
  return (
    <img
      src="/medina-logo.png"
      alt="Medina Remedies Limited"
      className={clsx("h-auto select-none", className)}
      draggable={false}
    />
  );
}
