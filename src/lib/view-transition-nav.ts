export type NavDirection = "forward" | "backward";

interface ViewTransitionLike {
  finished: Promise<void>;
  skipTransition?: () => void;
}

type StartViewTransitionFn = (
  callbackOrOptions:
    | (() => void | Promise<void>)
    | {
        update: () => void | Promise<void>;
        types?: string[];
      },
) => ViewTransitionLike;

let activeTransition: ViewTransitionLike | null = null;

export function transitionView(updateFn: () => void, direction: NavDirection): void {
  if (typeof window === "undefined" || typeof document === "undefined") {
    updateFn();
    return;
  }

  const prefersReduced =
    window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;
  const startVT = (
    document as Document & { startViewTransition?: StartViewTransitionFn }
  ).startViewTransition?.bind(document);

  if (!startVT || prefersReduced) {
    updateFn();
    return;
  }

  try {
    activeTransition?.skipTransition?.();
  } catch {
    // ignore
  }
  activeTransition = null;
  document.documentElement.dataset.navDir = direction;

  let vt: ViewTransitionLike;
  try {
    vt = startVT({
      update: updateFn,
      types: [direction],
    });
  } catch {
    vt = startVT(updateFn);
  }
  activeTransition = vt;
  void vt.finished.finally(() => {
    if (activeTransition === vt) {
      activeTransition = null;
      delete document.documentElement.dataset.navDir;
    }
  });
}
