import { describe, expect, it } from "vitest";
import { checkReport } from "./App";

const offer = { version: "0.2.0", current: "0.1.0", notes: null };

describe("what a check someone asked for says in the status strip", () => {
  it("says it is checking, and keeps listening", () => {
    expect(checkReport({ status: "checking" }, "0.1.0")).toEqual({ status: { text: "Checking for updates…", tone: "info" }, done: false });
  });

  it("says this is the newest version", () => {
    expect(checkReport({ status: "current" }, "0.1.0")).toEqual({
      status: { text: "Flowmap 0.1.0 is the newest version", tone: "info" },
      done: true,
    });
  });

  it("names the version on offer, so it no longer says it is checking", () => {
    expect(checkReport({ status: "available", update: offer }, "0.1.0")).toEqual({
      status: { text: "Flowmap 0.2.0 is available", tone: "info" },
      done: true,
    });
  });

  it("reports a failed check as an error, and leaves a failed install to the banner", () => {
    expect(checkReport({ status: "failed", message: "Couldn't check for updates: offline" }, "0.1.0")).toEqual({
      status: { text: "Couldn't check for updates: offline", tone: "error" },
      done: true,
    });
    expect(checkReport({ status: "failed", message: "The update didn't install.", update: offer }, "0.1.0")).toBeNull();
  });

  it("says nothing while installing or before any check", () => {
    expect(checkReport({ status: "installing", update: offer, percent: 10 }, "0.1.0")).toBeNull();
    expect(checkReport({ status: "idle" }, "0.1.0")).toBeNull();
  });
});
