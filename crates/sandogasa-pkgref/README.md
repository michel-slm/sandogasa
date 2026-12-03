# sandogasa-pkgref

Reads what a person gives to name an RPM package, and finds the source
package behind it.

A tool that asks "which package?" is answered with whatever the person
has in front of them. This crate tells these apart:

| Given | Read as |
|---|---|
| `zlib`, `zlib-devel`, `pkgconfig(zlib)` | a name: a source package's, a binary package's, or a Provide |
| `zlib-devel.x86_64` | the same name, as `dnf` lists it |
| `zlib-1.2.11-40.el9`, `zlib-1:1.2.11-40.el9.x86_64` | a build, with its epoch and architecture when given |
| `zlib-1.2.11-40.el9.src.rpm`, `./RPMS/zlib-devel-1.2.11-40.el9.x86_64.rpm` | an RPM file |
| `/usr/lib64/libz.so.1` | a file some package ships |

It works in three steps, and a caller takes as many as it needs.

## Reading the text

`Reference::parse` reads the text as one of the four kinds above, and
looks nothing up. Text is a build only when its version and its release
both start with a digit, so `java-21-openjdk` and `gcc-toolset-13-gcc`
stay names.

```rust
use sandogasa_pkgref::Reference;

let typed = Reference::parse("zlib-devel-1.2.11-40.el9.x86_64").unwrap();
assert_eq!(typed.name(), Some("zlib-devel"));
assert_eq!(typed.build().unwrap().dist_major(), Some(9));

assert_eq!(
    Reference::parse("java-21-openjdk").unwrap(),
    Reference::Name("java-21-openjdk".to_string())
);
```

`Nevra::parse` splits text already known to name a build, such as a Koji
NVR or an RPM file's name, at its last two dashes, whatever the parts
hold. It takes a trailing `.arch` and `.rpm`, and an epoch written as
`name-1:version-release` or as `1:name-version-release`.

```rust
use sandogasa_pkgref::Nevra;

let build = Nevra::parse("glibc-2:2.40-1.fc42.x86_64.rpm").unwrap();
assert_eq!(build.epoch.as_deref(), Some("2"));
assert_eq!(build.nvr(), "glibc-2.40-1.fc42");
```

## Reading a package's header

`Rpm` runs `rpm` to read a package's own header: of an RPM file
(`of_file`), of an installed build (`of_installed`), or of the installed
package that owns a file (`of_owner`). A `Header` carries the build, its
Vendor tag and the source package it was built from. Each answers `None`
when there is no such file or package here.

## Asking a release's repositories

`resolve::Lookup` asks a release's repositories about a name or a path,
and `FedrqLookup` implements it with `fedrq`, in the release's own
repositories or EPEL's. `resolve::found` reads an answer:

- `Source`: the name is a source package there;
- `BuiltFrom`: it is none, and these source packages build the binary
  packages named so, providing it or shipping it;
- `Nothing`.

The same name is built from different source packages in different
releases: `zlib-devel` from `zlib` in CentOS Stream 9, and from `zlib-ng`
in 10. `resolve::across` asks several releases side by side, and
`resolve::verdict` says whether they agree.

## External tools

- `rpm`, for `header`.
- [`fedrq`](https://fedrq.gtmx.me/), for `resolve::FedrqLookup`.

The caller checks that each is installed before using the part that
needs it.

## License

Licensed under either of

- [Apache License, Version 2.0](LICENSE-APACHE)
- [MIT License](LICENSE-MIT)

at your option.
