//! [`OwnershipApi`] for the Drive client (OWN-012): the Drive v3 calls behind
//! recursive ownership transfer between Google accounts.
//!
//! * offer: `permissions.update(role=writer, pendingOwner=true)` on the
//!   recipient's permission (a writer permission is created first where they have
//!   none, without an email; Drive ignores `pendingOwner` on that first call);
//! * accept: `permissions.update(role=owner)` with `transferOwnership=true` on the
//!   signed-in user's own permission;
//! * "is this offered to me?": the file's `capabilities.canAcceptOwnership`.

use std::collections::BTreeMap;

use gds_core::ownership::{Incoming, OwnItem, OwnershipApi};
use gds_core::remote::{RemoteError, FOLDER_MIME};
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

use crate::client::{escape_query, DriveClient, TokenProvider};

/// Folder property set on an offered folder: the recipient's email.
pub const PROP_OFFER_TO: &str = "gds_xfer_to";
/// Folder property set on an offered folder: who offered it.
pub const PROP_OFFER_FROM: &str = "gds_xfer_from";

const ITEM_FIELDS: &str = "id,name,mimeType,ownedByMe,owners(emailAddress),capabilities(canAcceptOwnership),permissions(emailAddress,pendingOwner)";
/// Most items of "Shared with me" looked at for offers.
const SHARED_SCAN_LIMIT: usize = 5000;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Caps {
    #[serde(default)]
    can_accept_ownership: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Person {
    #[serde(default)]
    email_address: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemJson {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    mime_type: String,
    #[serde(default)]
    owned_by_me: bool,
    #[serde(default)]
    owners: Vec<Person>,
    #[serde(default)]
    capabilities: Caps,
    /// Shown only to people who can share the item.
    #[serde(default)]
    permissions: Vec<PermJson>,
    #[serde(default)]
    properties: BTreeMap<String, String>,
}

impl From<ItemJson> for OwnItem {
    fn from(f: ItemJson) -> Self {
        Self {
            is_folder: f.mime_type == FOLDER_MIME,
            owner: f.owners.into_iter().find_map(|p| p.email_address),
            me_pending: f.capabilities.can_accept_ownership,
            pending_owners: f
                .permissions
                .iter()
                .filter(|p| p.pending_owner)
                .filter_map(|p| p.email_address.as_deref().map(str::to_lowercase))
                .collect(),
            owned_by_me: f.owned_by_me,
            name: f.name,
            id: f.id,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemPage {
    #[serde(default)]
    files: Vec<ItemJson>,
    #[serde(default)]
    next_page_token: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PermJson {
    #[serde(default)]
    id: String,
    #[serde(default)]
    email_address: Option<String>,
    #[serde(default)]
    pending_owner: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PermPage {
    #[serde(default)]
    permissions: Vec<PermJson>,
    #[serde(default)]
    next_page_token: Option<String>,
}

impl<T: TokenProvider> DriveClient<T> {
    /// Lists items matching `q` (all pages, up to `limit`).
    async fn own_query(
        &self,
        q: &str,
        extra_fields: &str,
        limit: usize,
    ) -> Result<Vec<ItemJson>, RemoteError> {
        let mut out = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut u = self.url(self.api_base(), &["files"])?;
            {
                let mut qp = u.query_pairs_mut();
                qp.append_pair("q", q)
                    .append_pair("pageSize", "1000")
                    .append_pair("supportsAllDrives", "true")
                    .append_pair("includeItemsFromAllDrives", "true")
                    .append_pair(
                        "fields",
                        &format!("nextPageToken,files({ITEM_FIELDS}{extra_fields})"),
                    );
                if let Some(p) = &page {
                    qp.append_pair("pageToken", p);
                }
            }
            let got: ItemPage = self.get_json(u).await?;
            out.extend(got.files);
            match got.next_page_token {
                Some(t) if out.len() < limit => page = Some(t),
                _ => break,
            }
        }
        out.truncate(limit);
        Ok(out)
    }

    async fn my_email(&self) -> Result<String, RemoteError> {
        Ok(self.about().await?.email_address)
    }
}

impl<T: TokenProvider> OwnershipApi for DriveClient<T> {
    async fn item(&self, id: &str) -> Result<OwnItem, RemoteError> {
        let mut u = self.url(self.api_base(), &["files", id])?;
        u.query_pairs_mut()
            .append_pair("supportsAllDrives", "true")
            .append_pair("fields", ITEM_FIELDS);
        Ok(self.get_json::<ItemJson>(u).await?.into())
    }

    async fn children(&self, folder_id: &str) -> Result<Vec<OwnItem>, RemoteError> {
        let q = format!("{} in parents and trashed = false", escape_query(folder_id));
        Ok(self
            .own_query(&q, "", usize::MAX)
            .await?
            .into_iter()
            .map(OwnItem::from)
            .collect())
    }

    async fn recipient_permission(
        &self,
        file_id: &str,
        email: &str,
        notify: bool,
    ) -> Result<String, RemoteError> {
        // An existing permission (direct or inherited) for this person?
        let mut page: Option<String> = None;
        loop {
            let mut u = self.url(self.api_base(), &["files", file_id, "permissions"])?;
            {
                let mut qp = u.query_pairs_mut();
                qp.append_pair("supportsAllDrives", "true")
                    .append_pair("pageSize", "100")
                    .append_pair(
                        "fields",
                        "nextPageToken,permissions(id,emailAddress,pendingOwner)",
                    );
                if let Some(p) = &page {
                    qp.append_pair("pageToken", p);
                }
            }
            let got: PermPage = self.get_json(u).await?;
            if let Some(p) = got.permissions.iter().find(|p| {
                p.email_address
                    .as_deref()
                    .is_some_and(|e| e.eq_ignore_ascii_case(email))
            }) {
                return Ok(p.id.clone());
            }
            match got.next_page_token {
                Some(t) => page = Some(t),
                None => break,
            }
        }
        let mut u = self.url(self.api_base(), &["files", file_id, "permissions"])?;
        {
            let mut qp = u.query_pairs_mut();
            qp.append_pair("supportsAllDrives", "true")
                .append_pair("fields", "id")
                .append_pair("sendNotificationEmail", if notify { "true" } else { "false" });
            if notify {
                qp.append_pair(
                    "emailMessage",
                    "I'm transferring ownership of this folder to you with GD Sync. \
                     Accept it in GD Sync (Ownership tab) or in Google Drive.",
                );
            }
        }
        let body = json!({"role": "writer", "type": "user", "emailAddress": email});
        let resp = self.send_json(Method::POST, u, body).await?;
        let p: PermJson = resp
            .json()
            .await
            .map_err(|e| RemoteError::Network(e.to_string()))?;
        Ok(p.id)
    }

    async fn offer(&self, file_id: &str, perm_id: &str) -> Result<(), RemoteError> {
        let mut u = self.url(self.api_base(), &["files", file_id, "permissions", perm_id])?;
        u.query_pairs_mut()
            .append_pair("supportsAllDrives", "true")
            .append_pair("fields", "id,pendingOwner");
        self.send_json(Method::PATCH, u, json!({"role": "writer", "pendingOwner": true}))
            .await
            .map(drop)
    }

    async fn is_pending(&self, file_id: &str, perm_id: &str) -> Result<bool, RemoteError> {
        let mut u = self.url(self.api_base(), &["files", file_id, "permissions", perm_id])?;
        u.query_pairs_mut()
            .append_pair("supportsAllDrives", "true")
            .append_pair("fields", "id,pendingOwner");
        Ok(self.get_json::<PermJson>(u).await?.pending_owner)
    }

    async fn my_permission_id(&self) -> Result<String, RemoteError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct User {
            #[serde(default)]
            permission_id: String,
        }
        #[derive(Deserialize)]
        struct About {
            user: User,
        }
        let mut u = self.url(self.api_base(), &["about"])?;
        u.query_pairs_mut().append_pair("fields", "user(permissionId)");
        let id = self.get_json::<About>(u).await?.user.permission_id;
        if id.is_empty() {
            return Err(RemoteError::Other(
                "Google did not return your permission ID".into(),
            ));
        }
        Ok(id)
    }

    async fn accept(&self, file_id: &str, my_perm: &str) -> Result<(), RemoteError> {
        let mut u = self.url(self.api_base(), &["files", file_id, "permissions", my_perm])?;
        u.query_pairs_mut()
            .append_pair("supportsAllDrives", "true")
            .append_pair("transferOwnership", "true")
            .append_pair("fields", "id");
        self.send_json(Method::PATCH, u, json!({"role": "owner"}))
            .await
            .map(drop)
    }

    async fn tag_offer(&self, folder_id: &str, email: &str) -> Result<(), RemoteError> {
        let from = self.my_email().await.unwrap_or_default();
        let mut u = self.url(self.api_base(), &["files", folder_id])?;
        u.query_pairs_mut()
            .append_pair("supportsAllDrives", "true")
            .append_pair("fields", "id");
        let body = json!({"properties": {PROP_OFFER_TO: email.to_lowercase(), PROP_OFFER_FROM: from}});
        self.send_json(Method::PATCH, u, body).await.map(drop)
    }

    async fn incoming(&self) -> Result<Vec<Incoming>, RemoteError> {
        let me = self.my_email().await?.to_lowercase();
        // Folders GD Sync tagged for this account (they may sit deep in a tree).
        let tagged_q = format!(
            "properties has {{ key='{PROP_OFFER_TO}' and value={} }} and trashed = false",
            escape_query(&me)
        );
        let mut found = self.own_query(&tagged_q, ",properties", 500).await?;
        // Anything in "Shared with me" offered to this account (e.g. from the Drive website).
        let shared = self
            .own_query(
                "sharedWithMe = true and trashed = false",
                ",properties",
                SHARED_SCAN_LIMIT,
            )
            .await?;
        found.extend(
            shared
                .into_iter()
                .filter(|f| f.capabilities.can_accept_ownership == Some(true)),
        );
        let mut seen = std::collections::HashSet::new();
        Ok(found
            .into_iter()
            .filter(|f| seen.insert(f.id.clone()))
            .filter(|f| !f.owned_by_me)
            .map(|f| Incoming {
                folder_pending: f.capabilities.can_accept_ownership == Some(true),
                from: f
                    .properties
                    .get(PROP_OFFER_FROM)
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .or_else(|| f.owners.iter().find_map(|p| p.email_address.clone())),
                id: f.id,
                name: f.name,
            })
            .collect())
    }
}
