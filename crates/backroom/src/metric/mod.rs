//! Resource metrics: values (`count`, `sum`, `avg`, `min`, `max`, with a sparkline or a target),
//! trends (split by an enum or bool column, or compared with the previous period), and
//! partitions, resolved inside the actor's list scope and only over columns the actor may read.
//! Every metric resolves to typed, exact [`WidgetData`] in an [`ItemResult`] envelope.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::time::Duration;

use futures::StreamExt;
use futures::future::BoxFuture;
use jiff::ToSpan;
use jiff::civil::Date;
use laravel::model::Column;
use schemars::JsonSchema;
use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::data::{
    self, ChartData, ChartKind, Compare, ErrorBody, Format, IntoChartSummaries, ItemKind, ItemOutcome, ItemResult, Num,
    Polarity, ProgressCard, Series, Shape, TotalKind, ValueCard, WidgetData, XAxis,
};
use crate::layout::{Size, Span};
use crate::policy::Clause;
use crate::resource::{AggregateOp, AggregateRows, ErasedResource, GroupKey, ListMembership};
use crate::schema::{Display, FieldDef, FieldType};
use crate::security::enforce::{self, authorize};
use crate::security::{FilterExpr, FilterValue, Op, can_read_field};

mod compute;
mod def;
mod resolve;

/// The header figures a trend declares with [`Metric::summary`].
pub use crate::data::ChartSummary;
pub(crate) use compute::*;
pub use def::*;
pub use resolve::*;

/// Builds a resource file's metric list: `metrics![Metric::count("Drafts"), ..]`.
#[macro_export]
macro_rules! metrics {
    ($($metric:expr),* $(,)?) => {
        $crate::metric::Metrics::new()$(.with($metric))*
    };
}
