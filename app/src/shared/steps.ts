// The steps of an install over SSH, by name. One list for the installer (which reports each step) and the page (which
// shows every step of the plan from the moment the system is known, pending ones included).
export const STEP = {
  detect: "Detect the system",
  find: "Find the bundled Manager",
  folders: "Create folders",
  stop: "Stop the running Manager",
  upload: "Upload the Manager",
  check: "Check the upload",
  install: "Install the Manager",
  service: "Start the service",
  linger: "Keep it running after logout",
  task: "Start the task",
  pair: "Pair",
} as const;

/** The steps before the system is known: what the page lists when the install starts. */
export const FIRST_STEPS: string[] = [STEP.detect, STEP.find];

/** Every step in order, by the remote system's OS. */
export const PLAN: Record<"linux" | "windows", string[]> = {
  linux: [STEP.detect, STEP.find, STEP.folders, STEP.upload, STEP.check, STEP.install, STEP.service, STEP.linger, STEP.pair],
  windows: [STEP.detect, STEP.find, STEP.folders, STEP.stop, STEP.upload, STEP.check, STEP.task, STEP.pair],
};
