import { useReactFlow } from "@xyflow/react";
import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import type { Placed } from "../layout";
import { focusRect, shotOf } from "../model/camera";
import { GLIDE_MS, motionMs } from "../model/motion";
import type { Camera } from "../model/saved";
import type { View } from "../types";

export interface CameraControl {
  /** The element the diagram fills, which the camera fits to. */
  readonly stageRef: RefObject<HTMLDivElement | null>;
  /** After the next layout, show box `focus`, or everything for null. */
  readonly frameNext: (focus: string | null) => void;
  /** Show box `focus` now, without a new layout. */
  readonly frameNow: (focus: string) => void;
  /** After the next layout, go back to a saved camera instead of framing. */
  readonly restoreNext: (camera: Camera | null) => void;
}

/** Where the diagram's camera goes after a layout: a saved camera, the box just opened, or everything. */
export function useCamera(view: View | null, placed: ReadonlyMap<string, Placed>): CameraControl {
  const flow = useReactFlow();
  const stageRef = useRef<HTMLDivElement>(null);
  // undefined: leave the camera where it is.
  const fitTo = useRef<string | null | undefined>(undefined);
  const restore = useRef<Camera | null>(null);
  const [asked, setAsked] = useState(0);

  useEffect(() => {
    if (fitTo.current === undefined || placed.size === 0 || !view) return;
    const camera = restore.current;
    const focus = fitTo.current;
    restore.current = null;
    fitTo.current = undefined;
    if (camera) {
      requestAnimationFrame(() => void flow.setViewport(camera));
      return;
    }
    const shot = shotOf(focusRect(view, placed, focus), stageRef.current?.getBoundingClientRect() ?? null, focus !== null);
    // After React Flow has taken the new nodes; the camera moves in the boxes' glide.
    const duration = motionMs(GLIDE_MS);
    requestAnimationFrame(() => {
      if ("camera" in shot) void flow.setViewport(shot.camera, { duration });
      else void flow.fitBounds(shot.fit, { padding: 0.08, duration });
    });
  }, [placed, view, flow, asked]);

  const frameNext = useCallback((focus: string | null) => {
    fitTo.current = focus;
  }, []);
  const frameNow = useCallback((focus: string) => {
    fitTo.current = focus;
    setAsked((n) => n + 1);
  }, []);
  const restoreNext = useCallback((camera: Camera | null) => {
    restore.current = camera;
  }, []);
  return { stageRef, frameNext, frameNow, restoreNext };
}
