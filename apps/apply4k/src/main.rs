use async_trait::async_trait;
use bpaf::*;
use either::Either;
use itertools::Itertools;
use kube::api::{DynamicObject, GroupVersionKind};
use kube::core::gvk::ParseGroupVersionError;
use serde::de::Deserialize;
use std::io::Read;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use futures::task::SpawnExt;
use tokio::fs;
use tokio::io;
use tokio::io::AsyncReadExt;
use tokio::task::JoinSet;
use tokio_stream::StreamExt;

#[derive(Debug, Clone, Bpaf)]
struct CliArgs {
    #[bpaf(positional("PATH"))]
    manifest_packages: Vec<PathBuf>,
}
impl CliArgs {
    fn load() -> Result<CliArgs, ParseFailure> {
        cli_args()
            .to_options()
            .run_inner(Args::current_args())
            .inspect_err(|e| log::warn!("Failed parsing args: {e:?}"))
    }
}

#[derive(Debug, Clone)]
enum AppError {
    Cli(ParseFailure),
}
impl From<ParseFailure> for AppError {
    fn from(value: ParseFailure) -> Self {
        AppError::Cli(value)
    }
}

struct TracedReader {
    extension: String,
    reader_instance: dyn std::io::Read,
}

#[async_trait]
trait Source: Send {
    async fn open(self: &mut Self) -> Result<Pin<Box<dyn io::AsyncRead>>, io::Error>;
    fn extension(self: &Self) -> String;
    fn symbolic_name(self: &Self) -> String;
}

enum K8SManifestParseError {}
impl K8SManifestParseError {
    fn missing_gvk(source: &str) -> K8SManifestParseError {
        todo!()
    }

    fn invalid_gvk(source: &str, error: ParseGroupVersionError) -> K8SManifestParseError {
        todo!()
    }
}
impl From<serde_yaml::Error> for K8SManifestParseError {
    fn from(value: serde_yaml::Error) -> Self {
        todo!()
    }
}
impl From<serde_json::Error> for K8SManifestParseError {
    fn from(value: serde_json::Error) -> Self {
        todo!()
    }
}

enum K8SApplyError {
    SourceFailure {
        source_name: String,
        error: std::io::Error,
    },
    InvalidFormat,
    InvalidManifest {
        source_name: String,
        parse_failures: Vec<K8SManifestParseError>,
    },
}
impl K8SApplyError {
    fn from_io(io_error: std::io::Error, source: &impl Source) -> K8SApplyError {
        K8SApplyError::SourceFailure {
            source_name: source.symbolic_name(),
            error: io_error,
        }
    }
}
enum SupportedManifestFormat {
    YAML,
    JSON,
}
impl SupportedManifestFormat {
    fn from_extension(extension: &str) -> Option<SupportedManifestFormat> {
        if extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml") {
            Some(SupportedManifestFormat::YAML)
        } else if extension.eq_ignore_ascii_case("json") {
            Some(SupportedManifestFormat::JSON)
        } else {
            None
        }
    }
}

enum Deser<'de, R> {
    FromJson(serde_json::Deserializer<R>),
    FromYaml(serde_yaml::Deserializer<'de>),
}
impl<'de, R> Deser<'de, R> {
    fn run<
        FJ: FnOnce(serde_json::Deserializer<R>) -> RR,
        FY: FnOnce(serde_yaml::Deserializer<'de>) -> RR,
        RR,
    >(
        self: Self,
        fj: FJ,
        fy: FY,
    ) -> RR {
        match self {
            Deser::FromYaml(yaml) => fy(yaml),
            Deser::FromJson(json) => fj(json),
        }
    }
}

#[derive(Debug, Clone)]
struct KubeObject {
    gvk: GroupVersionKind,
    raw_object: DynamicObject,
    source_document_name: String,
}

async fn parse_manifests(source: impl Source + Clone) -> Result<Vec<KubeObject>, K8SApplyError> {
    let mut content: Vec<u8> = Vec::new();
    source
        .clone()
        .open()
        .await
        .map_err(|e| K8SApplyError::from_io(e, &source))?
        .read_to_end(&mut content)
        .await
        .map_err(|e| K8SApplyError::from_io(e, &source))?;

    let mut documents = match SupportedManifestFormat::from_extension(source.extension().as_ref()) {
        Some(SupportedManifestFormat::JSON) => {
            vec![Either::Left(serde_json::Deserializer::from_slice(
                content.as_slice(),
            ))]
        }
        Some(SupportedManifestFormat::YAML) => {
            serde_yaml::Deserializer::from_slice(content.as_slice())
                .map(|v| Either::Right(v))
                .collect()
        }
        None => Err(K8SApplyError::InvalidFormat)?,
    };

    let (failures, parsed): (Vec<K8SManifestParseError>, Vec<KubeObject>) =
        documents.into_iter().enumerate().partition_map(|(i, v)| {
            Either::from(
                v.either(
                    |mut p| DynamicObject::deserialize(&mut p).map_err(K8SManifestParseError::from),
                    |p| DynamicObject::deserialize(p).map_err(K8SManifestParseError::from),
                )
                .and_then(|it| parse_single_kube_object(&source.symbolic_name(), it)),
            )
        });

    if !failures.is_empty() {
        Err(K8SApplyError::InvalidManifest {
            source_name: source.symbolic_name(),
            parse_failures: failures,
        })
    } else {
        Ok(parsed)
    }

    // k.send(kube::api::Request::create())
}

fn parse_single_kube_object(
    source: &str,
    object: DynamicObject,
) -> Result<KubeObject, K8SManifestParseError> {
    object
        .types
        .ok_or(K8SManifestParseError::missing_gvk(source))
        .and_then(|it| {
            GroupVersionKind::try_from(it)
                .map_err(|e| K8SManifestParseError::invalid_gvk(source, e))
        })
        .map(|gvk| KubeObject {
            gvk: gvk.clone(),
            raw_object: object,
            source_document_name: String::from(source),
        })
}

struct Kube;
impl Kube {
    async fn apply_object(self, object: KubeObject) -> () {
        todo!()
    }
}
struct KubeExt;
impl KubeExt {
    async fn dispatch(self, extension_kind: &str, object: KubeObject) -> () {
        todo!()
    }
}
struct ApplyDispatcher {
    kube: Kube,
    kube_ext: KubeExt,
}
impl ApplyDispatcher {
    async fn dispatch_object(self, object: KubeObject) -> () {
        let gvk = object.clone().gvk;
        match gvk.group.as_str() {
            "tools4k.client" => self.kube_ext.dispatch(&gvk.kind, object).await,
            _ => self.kube.apply_object(object).await,
        }
    }
}

async fn apply_kube_object(k: kube::Client, object: KubeObject) -> () {
    let namespace = object.raw_object.metadata.namespace;
    /*object.types.ok_or(K8SApplyError::InvalidManifest {})
    let gvk = if let Some(typeMeta) = object.types {
        GroupVersionKind::try_from(typeMeta)?
    } else {
    }*/
}

enum PackageError {}

#[derive(Clone)]
struct FileSource(PathBuf);
impl Source for FileSource {
    async fn open(self: &mut Self) -> Result<Pin<Box<dyn io::AsyncRead>>, io::Error> {
        let reader = fs::File::open(self.clone().0).await?;
        Ok(Pin::from(Box::from(reader)))
    }

    fn extension(self: &Self) -> String {
        todo!()
    }

    fn symbolic_name(self: &Self) -> String {
        todo!()
    }
}

#[derive(Clone)]
enum KubePackage {
    Directory(PathBuf),
    // Archive(...)
}
impl KubePackage {
    fn name(&self) -> String {
        match self {
            KubePackage::Directory(path) => path.file_name().unwrap().to_string_lossy().to_string(),
        }
    }

    fn _open_error(&self, error: std::io::Error) -> PackageError {
        todo!()
    }

    fn _list_error(&self, error: impl IntoIterator<Item = std::io::Error>) -> PackageError {
        todo!()
    }

    async fn list_content(self) -> Result<Vec<Either<KubePackage, Box<dyn Source>>>, PackageError> {
        match self.clone() {
            KubePackage::Directory(packageRoot) => {
                let dir_stream = tokio_stream::wrappers::ReadDirStream::new(
                    fs::read_dir(packageRoot)
                        .await
                        .map_err(|e| self._open_error(e))?,
                );
                let entries: Vec<Result<fs::DirEntry, io::Error>> = dir_stream.collect().await;
                let (entries, failures): (Vec<fs::DirEntry>, Vec<io::Error>) =
                    entries.into_iter().partition_result();
                if !failures.is_empty() {
                    Err(self._list_error(failures))?
                }

                let (results, failures): (
                    Vec<Either<KubePackage, Box<dyn Source>>>,
                    Vec<io::Error>,
                ) = tokio::task::JoinSet::from_iter(
                    entries
                        .iter()
                        .map(|entry| Self::from_file(entry.path())),
                )
                .join_all()
                .await
                .into_iter()
                .partition_result();
                
                if !failures.is_empty() {
                    Err(self._list_error(failures))?
                }
                
                Ok(results)
            }
        }
    }

    async fn from_file(
        file: PathBuf,
    ) -> Result<Either<KubePackage, Box<dyn Source>>, io::Error> {
        if file.is_dir() {
            Ok(Either::Left(KubePackage::Directory(file)))
        } else {
            Ok(Either::Right(Box::from(FileSource(file))))
        }

    }
}


fn extract_pattern(path: &PathBuf) -> String {
    path.to_string_lossy()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

async fn apply_packages(packages: Vec<Either<KubePackage, Box<dyn Source>>>, task_limit: tokio::sync::Semaphore) -> Result<(), PackageError> {
    let grouped: Vec<(String, Vec<Either<KubePackage, Box<dyn Source>>>)> = packages
        .into_iter()
        .chunk_by(|&pkg| pkg.either(|pkg| pkg.name(), |pkg| pkg.symbolic_name()))
        .into_iter()
        .map(|(key, group)| (key, group.collect()))
        .sorted_by_key(|(a, _)| a)
        .collect();

    for (_, group) in grouped {
        let mut join_set = JoinSet::new();
        for pkg in group {
            join_set.spawn(async move {
                let _ = task_limit.acquire().await.unwrap();
                match pkg {
                    Either::Left(pkg) => {
                        let sub_packages = pkg.list_content().await?;
                        Either::Left(apply_packages(sub_packages, task_limit).await?);
                    },
                    Either::Right(source) => {
                        let manifests = parse_manifests(source).await?;
                        for manifest in manifests {
                            ApplyDispatcher { kube: Kube, kube_ext: KubeExt }.dispatch_object(manifest).await;
                        }
                    }
                }
            });
        }
        join_set.join_all().await;
    }
    Ok(())
}

async fn run(paths: Vec<PathBuf>, task_limit: tokio::sync::Semaphore) {
    let mut grouped: Vec<(String, Vec<PathBuf>)> = paths
        .into_iter()
        .chunk_by(|path| extract_pattern(path))
        .into_iter()
        .map(|(key, group)| {
            let mut paths: Vec<_> = group.collect();
            paths.sort();
            (key, paths)
        })
        .sorted_by(|(a, _), (b, _)| a.cmp(b))
        .collect();

    for (_, inParallel) in grouped {
        let mut join_set = JoinSet::new();
        for path in inParallel {
            join_set.spawn(async move {
                match KubePackage::from_file(path).await.unwrap() {
                    Either::Left(pkg) => {
                        let _ = pkg.list_content().await;
                    }
                    Either::Right(source) => {
                        let _ = parse_manifests(source).await;
                    }
                }
            });
        }
        join_set.join_all().await;
    }

    loop {
    }
}

#[tokio::main]
async fn main() -> Result<(), AppError> {
    let args = CliArgs::load()?;

    run(args.manifest_packages).await;

    println!("{:?}", args);

    Ok(())
}
