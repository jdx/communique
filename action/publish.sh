#!/usr/bin/env bash
# Start the workflow that publishes a release, on the branch that this run is on.
set -euo pipefail

case "$STATUS" in
started | replaced) ;;
exists)
  # An earlier run may have stopped before this. Repeating it, or starting a
  # release by hand, continues the one that is there. A scheduled run leaves it.
  if [[ $GITHUB_EVENT_NAME != workflow_dispatch && $GITHUB_RUN_ATTEMPT == 1 ]]; then
    echo "$BRANCH is there already. Start this workflow by hand to publish it again."
    exit
  fi
  ;;
*) exit ;;
esac

if ! gh workflow run "$INPUT_PUBLISH_WORKFLOW" --ref "$GITHUB_REF" --field "branch=$BRANCH"; then
  echo "::error::$BRANCH is there, but $INPUT_PUBLISH_WORKFLOW didn't start. The job needs the permission actions: write, and the workflow the trigger workflow_dispatch with the input branch. Then repeat this job"
  exit 1
fi
echo "Started $INPUT_PUBLISH_WORKFLOW for \`$BRANCH\`" >>"$GITHUB_STEP_SUMMARY"
