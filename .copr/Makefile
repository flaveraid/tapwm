# Copr runs this to get the source package, see docs/packaging.md.
srpm:
	dnf -y install cargo git-core rpm-build zstd
	packaging/fedora/srpm.sh "$(outdir)"
