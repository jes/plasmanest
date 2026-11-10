# Private CAD inputs

Private CAD files may be used as local validation inputs only. Do not put their
contents, geometry, names, paths, identifying metadata or derived screenshots
into source, test fixtures, commit messages or git history.

Repository regression tests must use independently generated synthetic geometry.
Keep private validation projects and other derived artifacts outside the
repository or in an ignored local directory. Audit staged changes before commits.
