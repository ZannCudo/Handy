import { useEffect, useRef, useState } from "react";

const ROLL_MS = 350;

/**
 * Keeps the newest caption in view, rolling up to it instead of jumping.
 *
 * The scroll position moves at once and the text is then animated from where
 * it was, so there are no half-finished scrolls to tell apart from the
 * user's own. Only the user's input stops the following.
 */
export const useSmoothFollow = () => {
  const scrollRef = useRef<HTMLDivElement>(null);
  const flowRef = useRef<HTMLDivElement>(null);
  const rollRef = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const held = useRef(false);
  const usedUntil = useRef(0);
  const [behind, setBehind] = useState(false);

  const setStick = (value: boolean) => {
    stick.current = value;
    setBehind(!value);
  };

  useEffect(() => {
    const scroll = scrollRef.current;
    const flow = flowRef.current;
    const roll = rollRef.current;
    if (!scroll || !flow || !roll) return;
    const stillness = window.matchMedia("(prefers-reduced-motion: reduce)");
    let height = flow.offsetHeight;
    let width = flow.offsetWidth;

    const observer = new ResizeObserver(() => {
      const grew = flow.offsetHeight - height;
      // A rewrap after resizing is not new text.
      const rewrapped = flow.offsetWidth !== width;
      height = flow.offsetHeight;
      width = flow.offsetWidth;

      const selection = window.getSelection();
      const selecting =
        !!selection &&
        !selection.isCollapsed &&
        flow.contains(selection.anchorNode);
      if (!stick.current || selecting) return;
      scroll.scrollTop = scroll.scrollHeight;

      // A whole transcript arriving at once shouldn't fly past.
      const fits = grew > 0 && grew < scroll.clientHeight * 1.5;
      if (fits && !rewrapped && !stillness.matches) {
        roll.animate(
          [
            { transform: `translateY(${grew}px)` },
            { transform: "translateY(0)" },
          ],
          // "add": a line arriving mid-roll carries on from where it is.
          { duration: ROLL_MS, easing: "ease-out", composite: "add" },
        );
      }
    });
    observer.observe(scroll);
    observer.observe(flow);

    const release = () => {
      if (!held.current) return;
      held.current = false;
      usedUntil.current = performance.now() + 200;
    };
    window.addEventListener("pointerup", release);
    return () => {
      observer.disconnect();
      window.removeEventListener("pointerup", release);
    };
  }, []);

  const used = () => {
    usedUntil.current = performance.now() + 400;
  };

  const scrollHandlers = {
    onWheel: (event: React.WheelEvent) => {
      if (event.ctrlKey || event.metaKey) return;
      used();
      const scroll = scrollRef.current;
      if (
        event.deltaY < 0 &&
        scroll &&
        scroll.scrollHeight > scroll.clientHeight
      ) {
        setStick(false);
      }
    },
    onPointerDown: () => {
      held.current = true;
    },
    onKeyDown: used,
    onScroll: () => {
      const scroll = scrollRef.current;
      if (!scroll) return;
      const atBottom =
        scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 12;
      if (atBottom) setStick(true);
      else if (held.current || performance.now() < usedUntil.current) {
        setStick(false);
      }
    },
  };

  const jumpToLatest = () => {
    window.getSelection()?.removeAllRanges();
    setStick(true);
    const scroll = scrollRef.current;
    if (scroll) scroll.scrollTop = scroll.scrollHeight;
  };

  return { scrollRef, flowRef, rollRef, scrollHandlers, behind, jumpToLatest };
};
