### Fixed

- The pre-merge gate and the autonomous executor deny clippy warnings only when the
  repository's CI does. They always passed `-D warnings`, so in a repository whose CI
  accepts warnings, this one included, good work was refused for warnings already on
  `main`. The lint level is read from the CI definition and the scripts it runs. When CI
  runs no clippy that can be read, warnings are still denied. `autospec lint ci-clippy`
  prints the command (#3753).
