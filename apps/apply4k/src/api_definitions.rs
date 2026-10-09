use crate::k8s_parse::KubeObject;
use k8s_openapi::Resource;
use std::collections::HashMap;
use tokio::sync::RwLock;

struct ApiExtra {
    plural: String,
    scope: kube::discovery::Scope,
}

pub struct ApiDefinitions {
    cache: RwLock<HashMap<kube::core::gvk::GroupVersionKind, ApiExtra>>,
}
impl ApiDefinitions {
    pub fn new() -> Self {
        Self {
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub async fn init_from_k8s(&self, client: kube::Client) -> anyhow::Result<()> {
        let discovery = kube::Discovery::new(client).run().await?;

        for group in discovery.groups() {
            self.add(group).await;
        }

        Ok(())
    }

    pub async fn add(&self, group: &kube::discovery::ApiGroup) {
        for version in group.versions() {
            for (api, caps) in group.versioned_resources(version) {
                let gvk = kube::core::gvk::GroupVersionKind::gvk(
                    group.name(),
                    version,
                    api.kind.as_str(),
                );
                let scope = caps.scope;
                self.cache.write().await.insert(
                    gvk,
                    ApiExtra {
                        plural: api.plural.clone(),
                        scope,
                    },
                );
            }
        }
    }

    pub(crate) async fn add_from_dynobject(&self, obj: &KubeObject) -> anyhow::Result<()> {
        let candidate_crd_gvk = &obj.gvk;
        if candidate_crd_gvk != crd_gvk() {
            return Ok(());
        }
        let crd: k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition = obj.raw_object.clone().try_parse()?;

        let scope = if crd.spec.scope.to_ascii_lowercase() == "cluster" {
            kube::discovery::Scope::Cluster
        } else {
            kube::discovery::Scope::Namespaced
        };

        let plural = crd.spec.names.plural;

        for version in crd.spec.versions.iter() {
            let gvk = kube::core::gvk::GroupVersionKind::gvk(
                &crd.spec.group,
                &version.name,
                &crd.spec.names.kind,
            );

            self.cache.write().await.insert(
                gvk,
                ApiExtra {
                    plural: plural.clone(),
                    scope: scope.clone(),
                },
            );
        }

        Ok(())
    }

    pub async fn resolve_gvk(
        &self,
        gvk: &kube::core::gvk::GroupVersionKind,
    ) -> Option<(kube::api::ApiResource, kube::discovery::Scope)> {
        self.cache.read().await.get(&gvk).map(|it| {
            (
                kube::api::ApiResource::from_gvk_with_plural(gvk, &it.plural.as_str()),
                it.scope.clone(),
            )
        })
    }
}

fn crd_gvk() -> &'static kube::core::gvk::GroupVersionKind {
    static CRD_GVK: std::sync::LazyLock<kube::core::gvk::GroupVersionKind> =
        std::sync::LazyLock::new(|| {
            kube::core::gvk::GroupVersionKind::gvk(
        k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition::GROUP,
        k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition::VERSION,
        k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition::KIND,
    )
        });

    &*CRD_GVK
}
