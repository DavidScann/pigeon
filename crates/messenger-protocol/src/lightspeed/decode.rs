//! Bounded offline evaluation of a LightSpeed step tree.
//!
//! Each step is a JSON array whose first element is an opcode number. Every
//! other JSON value in a value position is a literal. The evaluator keeps a
//! table of numbered slots, as the official client does, and records each
//! stored-procedure call with its evaluated arguments.

use super::value::Value;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::Value as Json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

const MAX_PROCEDURE_NAME: usize = 128;
/// `-9223372036854775808` is the longest decimal form of an `i64`.
const MAX_I64_TEXT: usize = 20;

/// Step opcodes that this decoder evaluates, by protocol number.
pub mod opcode {
    /// `[1, step...]`: run each member step in order.
    pub const BLOCK: u64 = 1;
    /// `[2, slot]`: read a slot written earlier in the same response.
    pub const LOAD: u64 = 2;
    /// `[3, slot, value]`: write one slot.
    pub const STORE: u64 = 3;
    /// `[4, first_slot, count, value]`: write `count` consecutive slots from
    /// one result, usually a stored-procedure call.
    pub const STORE_ARRAY: u64 = 4;
    /// `[5, name, argument...]`: call a stored procedure.
    pub const CALL_STORED_PROCEDURE: u64 = 5;
    /// A client-side native operation. Opaque here: counted, not run.
    pub const CALL_NATIVE_OPERATION: u64 = 7;
    /// `[9]`: JavaScript `undefined`.
    pub const UNDEFINED: u64 = 9;
    /// `[16, "base64"]`: binary data.
    pub const TO_BLOB: u64 = 16;
    /// `[19, "decimal"]`: a signed 64-bit integer.
    pub const I64_FROM_STRING: u64 = 19;
    /// `[23, condition, then, else?]`.
    pub const IF: u64 = 23;
    /// `[26, value]`: logical negation.
    pub const NOT: u64 = 26;
    /// `[30, a, b]`: 64-bit integer equality.
    pub const I64_EQUAL: u64 = 30;
    /// A server log line. Opaque here: counted, not run.
    pub const LOGGER_LOG: u64 = 49;
    /// `[50]`: a new empty array.
    pub const ARRAY_CREATE: u64 = 50;
    /// `[51, array, value]`: the array with one more element.
    pub const ARRAY_APPEND: u64 = 51;
    /// `[52, array]`: the element count.
    pub const ARRAY_SIZE: u64 = 52;
    /// `[53]`: a new empty map.
    pub const MAP_CREATE: u64 = 53;
    /// `[55, map, key, value]`: set one member. A map read from a slot is
    /// shared, so the write updates that slot.
    pub const MAP_SET: u64 = 55;
    /// `[60]`: the client clock in milliseconds.
    pub const CURRENT_TIME_MS: u64 = 60;
    /// `[69, a, b]`: 64-bit integer addition.
    pub const I64_ADD: u64 = 69;

    /// Every opcode above. Any other number is refused.
    pub const SUPPORTED: &[u64] = &[
        BLOCK,
        LOAD,
        STORE,
        STORE_ARRAY,
        CALL_STORED_PROCEDURE,
        CALL_NATIVE_OPERATION,
        UNDEFINED,
        TO_BLOB,
        I64_FROM_STRING,
        IF,
        NOT,
        I64_EQUAL,
        LOGGER_LOG,
        ARRAY_CREATE,
        ARRAY_APPEND,
        ARRAY_SIZE,
        MAP_CREATE,
        MAP_SET,
        CURRENT_TIME_MS,
        I64_ADD,
    ];
}

/// The bound that stopped decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Payload,
    Depth,
    Work,
    StringLength,
    Calls,
    Arguments,
    Slot,
    Collection,
    Declarations,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The payload or envelope is not valid JSON.
    Json,
    /// The payload or envelope is valid JSON but not an object.
    NotAnObject,
    /// The payload object has no `step` member.
    MissingStep,
    /// An envelope member is missing or has the wrong JSON type.
    InvalidEnvelope(&'static str),
    /// The declared-procedure list is not a list of names.
    InvalidDeclarations,
    /// A step is empty, or does not start with a non-negative integer, or a
    /// literal stands where only a step may.
    MalformedStep,
    /// A JSON object stands where a value or step was expected.
    UnexpectedObject,
    /// The opcode is not one this decoder evaluates.
    UnsupportedOpcode(u64),
    /// The step has the wrong number of operands for its opcode.
    OperandCount { opcode: u64, found: usize },
    /// An operand has the wrong type for its opcode.
    OperandType { opcode: u64 },
    /// Step 19 text is not the decimal form of a signed 64-bit integer.
    InvalidI64,
    /// Step 16 text is not standard padded base64.
    InvalidBlob,
    /// 64-bit addition overflowed.
    I64Overflow,
    /// A condition evaluated to a value with no truth value.
    InvalidCondition,
    /// A load named a slot that nothing has written.
    UnsetSlot(u64),
    /// The procedure name is empty, too long, or not an identifier.
    InvalidProcedureName,
    /// The step tree called a procedure that the response did not declare.
    UndeclaredProcedure(String),
    /// An opaque step (native operation or log line) contains a
    /// stored-procedure call, which this decoder would otherwise lose.
    HiddenProcedureCall { opcode: u64 },
    /// A configured bound was exceeded.
    ResourceLimit(Limit),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LightSpeed response rejected: {self:?}")
    }
}

impl std::error::Error for DecodeError {}

/// Bounds on one decode. Work counts evaluated nodes plus copy costs.
///
/// `serde_json` refuses JSON nested deeper than 128 levels while parsing,
/// before these bounds apply, so `max_depth` above 127 has no effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeLimits {
    pub max_payload_bytes: usize,
    pub max_depth: usize,
    pub max_work: usize,
    pub max_string_bytes: usize,
    pub max_calls: usize,
    pub max_arguments: usize,
    pub max_slot: u64,
    pub max_collection_len: usize,
    pub max_declarations: usize,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self {
            max_payload_bytes: 16 * 1024 * 1024,
            max_depth: 64,
            max_work: 2_000_000,
            max_string_bytes: 512 * 1024,
            max_calls: 100_000,
            max_arguments: 512,
            max_slot: 65_535,
            max_collection_len: 4_096,
            max_declarations: 4_096,
        }
    }
}

/// One stored-procedure call, with its arguments evaluated.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcedureCall {
    pub name: String,
    pub args: Vec<Value>,
    /// The call ran inside a condition that depends on client-local state,
    /// which the decoder assumed to hold.
    pub guarded_by_local_state: bool,
}

/// The evaluated response.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightSpeedResponse {
    /// Calls on the followed path, in execution order.
    pub calls: Vec<ProcedureCall>,
    /// Calls in `else` arms of undecidable conditions. They were dry-run
    /// for the record and are not part of the followed path.
    pub not_taken: Vec<ProcedureCall>,
    /// Native-operation and log steps that were skipped.
    pub opaque_steps: usize,
}

/// A decoded socket publish response: `{request_id, payload, sp, target}`.
#[derive(Clone, Debug, PartialEq)]
pub struct PublishResponse {
    /// Absent for server-initiated pushes.
    pub request_id: Option<i64>,
    pub target: Option<i64>,
    pub response: LightSpeedResponse,
}

#[derive(Clone, Debug, Default)]
pub struct Decoder {
    limits: DecodeLimits,
    current_time_ms: Option<i64>,
}

impl Decoder {
    pub fn new(limits: DecodeLimits) -> Self {
        Self {
            limits,
            current_time_ms: None,
        }
    }

    /// Supply the client clock for step 60. Without it the step is
    /// [`Value::Unknown`].
    pub fn with_current_time_ms(mut self, now_ms: i64) -> Self {
        self.current_time_ms = Some(now_ms);
        self
    }

    pub fn limits(&self) -> &DecodeLimits {
        &self.limits
    }

    /// Decode a payload string, the JSON object with a `step` member, given
    /// the procedure names the response declared. A `null` step is an empty
    /// response.
    pub fn decode_payload<S: AsRef<str>>(
        &self,
        payload: &str,
        declared: &[S],
    ) -> Result<LightSpeedResponse, DecodeError> {
        if payload.len() > self.limits.max_payload_bytes {
            return Err(DecodeError::ResourceLimit(Limit::Payload));
        }
        let json: Json = serde_json::from_str(payload).map_err(|_| DecodeError::Json)?;
        let Json::Object(object) = json else {
            return Err(DecodeError::NotAnObject);
        };
        match object.get("step") {
            None => Err(DecodeError::MissingStep),
            Some(Json::Null) => Ok(LightSpeedResponse::default()),
            Some(step) => self.decode_step_tree(step, declared),
        }
    }

    /// Decode an already parsed root step.
    pub fn decode_step_tree<S: AsRef<str>>(
        &self,
        step: &Json,
        declared: &[S],
    ) -> Result<LightSpeedResponse, DecodeError> {
        if declared.len() > self.limits.max_declarations {
            return Err(DecodeError::ResourceLimit(Limit::Declarations));
        }
        let mut machine = Machine {
            limits: &self.limits,
            current_time_ms: self.current_time_ms,
            declared: declared.iter().map(AsRef::as_ref).collect(),
            slots: HashMap::new(),
            work: 0,
            mode: Mode::Followed,
            out: LightSpeedResponse::default(),
        };
        machine.statement(step, 1)?;
        Ok(machine.out)
    }

    /// Decode a socket publish response. Its `payload` is a JSON string, and
    /// its `sp` member lists the declared procedures.
    pub fn decode_publish_response(&self, frame: &str) -> Result<PublishResponse, DecodeError> {
        // The payload is embedded as an escaped string, which can double it.
        if frame.len() > self.limits.max_payload_bytes.saturating_mul(2) {
            return Err(DecodeError::ResourceLimit(Limit::Payload));
        }
        let json: Json = serde_json::from_str(frame).map_err(|_| DecodeError::Json)?;
        let Json::Object(object) = json else {
            return Err(DecodeError::NotAnObject);
        };
        let request_id = optional_i64(&object, "request_id")?;
        let target = optional_i64(&object, "target")?;
        let declared = match object.get("sp") {
            None | Some(Json::Null) => Vec::new(),
            Some(list) => self.declared_procedures(list)?,
        };
        let payload = object
            .get("payload")
            .and_then(Json::as_str)
            .ok_or(DecodeError::InvalidEnvelope("payload"))?;
        let response = self.decode_payload(payload, &declared)?;
        Ok(PublishResponse {
            request_id,
            target,
            response,
        })
    }

    /// Read a declared-procedure list. Accepts the socket form, a list of
    /// names, and the GraphQL and bootstrap form, a list of objects with a
    /// `name` member.
    pub fn declared_procedures(&self, list: &Json) -> Result<Vec<String>, DecodeError> {
        let Json::Array(items) = list else {
            return Err(DecodeError::InvalidDeclarations);
        };
        if items.len() > self.limits.max_declarations {
            return Err(DecodeError::ResourceLimit(Limit::Declarations));
        }
        items
            .iter()
            .map(|item| {
                let name = match item {
                    Json::String(name) => name.as_str(),
                    Json::Object(members) => members
                        .get("name")
                        .and_then(Json::as_str)
                        .ok_or(DecodeError::InvalidDeclarations)?,
                    _ => return Err(DecodeError::InvalidDeclarations),
                };
                if name.is_empty() || name.len() > MAX_PROCEDURE_NAME {
                    return Err(DecodeError::InvalidDeclarations);
                }
                Ok(name.to_owned())
            })
            .collect()
    }
}

/// [`Decoder::decode_payload`] with default limits.
pub fn decode_payload<S: AsRef<str>>(
    payload: &str,
    declared: &[S],
) -> Result<LightSpeedResponse, DecodeError> {
    Decoder::default().decode_payload(payload, declared)
}

/// [`Decoder::decode_publish_response`] with default limits.
pub fn decode_publish_response(frame: &str) -> Result<PublishResponse, DecodeError> {
    Decoder::default().decode_publish_response(frame)
}

fn optional_i64(
    object: &serde_json::Map<String, Json>,
    key: &'static str,
) -> Result<Option<i64>, DecodeError> {
    match object.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(value) => value
            .as_i64()
            .map(Some)
            .ok_or(DecodeError::InvalidEnvelope(key)),
    }
}

/// Where the evaluator is relative to undecidable conditions.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// No undecidable condition encloses this point.
    Followed,
    /// Inside a `then` arm the decoder assumed was taken.
    Assumed,
    /// Inside an `else` arm that is only dry-run.
    NotTaken,
}

struct Machine<'a> {
    limits: &'a DecodeLimits,
    current_time_ms: Option<i64>,
    declared: HashSet<&'a str>,
    slots: HashMap<u64, Value>,
    work: usize,
    mode: Mode,
    out: LightSpeedResponse,
}

impl Machine<'_> {
    fn charge(&mut self, units: usize) -> Result<(), DecodeError> {
        self.work = self.work.saturating_add(units);
        if self.work > self.limits.max_work {
            return Err(DecodeError::ResourceLimit(Limit::Work));
        }
        Ok(())
    }

    fn enter(&mut self, depth: usize) -> Result<(), DecodeError> {
        if depth > self.limits.max_depth {
            return Err(DecodeError::ResourceLimit(Limit::Depth));
        }
        self.charge(1)
    }

    fn check_string(&self, text: &str) -> Result<(), DecodeError> {
        if text.len() > self.limits.max_string_bytes {
            return Err(DecodeError::ResourceLimit(Limit::StringLength));
        }
        Ok(())
    }

    /// A step whose result is discarded: the root, a block member or an arm.
    fn statement(&mut self, node: &Json, depth: usize) -> Result<(), DecodeError> {
        match node {
            Json::Array(items) => self.step(items, depth).map(drop),
            Json::Object(_) => Err(DecodeError::UnexpectedObject),
            _ => Err(DecodeError::MalformedStep),
        }
    }

    /// An `if` arm. `null` means there is nothing to run.
    fn arm(&mut self, node: &Json, depth: usize) -> Result<(), DecodeError> {
        if node.is_null() {
            return Ok(());
        }
        self.statement(node, depth)
    }

    fn value(&mut self, node: &Json, depth: usize) -> Result<Value, DecodeError> {
        let literal = match node {
            Json::Array(items) => return self.step(items, depth),
            Json::Object(_) => return Err(DecodeError::UnexpectedObject),
            literal => literal,
        };
        self.enter(depth)?;
        Ok(match literal {
            Json::Bool(value) => Value::Bool(*value),
            // Without the arbitrary-precision feature every number has an
            // f64 form. A huge integer literal came from a JavaScript double.
            Json::Number(number) => Value::F64(number.as_f64().ok_or(DecodeError::MalformedStep)?),
            Json::String(text) => {
                self.check_string(text)?;
                Value::String(text.clone())
            }
            _ => Value::Null,
        })
    }

    fn slot(&self, code: u64, node: &Json) -> Result<u64, DecodeError> {
        let slot = node
            .as_u64()
            .ok_or(DecodeError::OperandType { opcode: code })?;
        if slot > self.limits.max_slot {
            return Err(DecodeError::ResourceLimit(Limit::Slot));
        }
        Ok(slot)
    }

    fn step(&mut self, items: &[Json], depth: usize) -> Result<Value, DecodeError> {
        self.enter(depth)?;
        let (code, operands) = items.split_first().ok_or(DecodeError::MalformedStep)?;
        let code = code.as_u64().ok_or(DecodeError::MalformedStep)?;
        let inner = depth + 1;
        match code {
            opcode::BLOCK => {
                for member in operands {
                    self.statement(member, inner)?;
                }
                Ok(Value::Undefined)
            }
            opcode::LOAD => {
                let [slot] = fixed(code, operands)?;
                let slot = self.slot(code, slot)?;
                let cost = self
                    .slots
                    .get(&slot)
                    .map(Value::cost)
                    .ok_or(DecodeError::UnsetSlot(slot))?;
                self.charge(cost)?;
                Ok(self.slots[&slot].clone())
            }
            opcode::STORE => {
                let [slot, value] = fixed(code, operands)?;
                let slot = self.slot(code, slot)?;
                let value = self.value(value, inner)?;
                self.slots.insert(slot, value);
                Ok(Value::Undefined)
            }
            opcode::STORE_ARRAY => self.store_array(operands, inner),
            opcode::CALL_STORED_PROCEDURE => self.call(operands, inner),
            opcode::CALL_NATIVE_OPERATION | opcode::LOGGER_LOG => {
                self.opaque(code, operands, inner)
            }
            opcode::UNDEFINED => {
                fixed::<0>(code, operands)?;
                Ok(Value::Undefined)
            }
            opcode::TO_BLOB => {
                let [text] = fixed(code, operands)?;
                let text = text
                    .as_str()
                    .ok_or(DecodeError::OperandType { opcode: code })?;
                self.check_string(text)?;
                BASE64
                    .decode(text)
                    .map(Value::Blob)
                    .map_err(|_| DecodeError::InvalidBlob)
            }
            opcode::I64_FROM_STRING => {
                let [text] = fixed(code, operands)?;
                let text = text
                    .as_str()
                    .ok_or(DecodeError::OperandType { opcode: code })?;
                self.check_string(text)?;
                parse_i64(text).map(Value::I64)
            }
            opcode::IF => self.conditional(operands, inner),
            opcode::NOT => {
                let [operand] = fixed(code, operands)?;
                let operand = self.value(operand, inner)?;
                Ok(match truth(&operand)? {
                    Some(value) => Value::Bool(!value),
                    None => Value::Unknown,
                })
            }
            opcode::I64_EQUAL => {
                let [left, right] = fixed(code, operands)?;
                let left = self.integer(code, left, inner)?;
                let right = self.integer(code, right, inner)?;
                Ok(match (left, right) {
                    (Some(left), Some(right)) => Value::Bool(left == right),
                    _ => Value::Unknown,
                })
            }
            opcode::I64_ADD => {
                let [left, right] = fixed(code, operands)?;
                let left = self.integer(code, left, inner)?;
                let right = self.integer(code, right, inner)?;
                match (left, right) {
                    (Some(left), Some(right)) => left
                        .checked_add(right)
                        .map(Value::I64)
                        .ok_or(DecodeError::I64Overflow),
                    _ => Ok(Value::Unknown),
                }
            }
            opcode::ARRAY_CREATE => {
                fixed::<0>(code, operands)?;
                Ok(Value::Array(Vec::new()))
            }
            opcode::ARRAY_APPEND => {
                let [array, item] = fixed(code, operands)?;
                let array = self.value(array, inner)?;
                let item = self.value(item, inner)?;
                match array {
                    Value::Array(mut items) => {
                        if items.len() >= self.limits.max_collection_len {
                            return Err(DecodeError::ResourceLimit(Limit::Collection));
                        }
                        self.check_nesting(&item)?;
                        items.push(item);
                        Ok(Value::Array(items))
                    }
                    Value::Unknown => Ok(Value::Unknown),
                    _ => Err(DecodeError::OperandType { opcode: code }),
                }
            }
            opcode::ARRAY_SIZE => {
                let [array] = fixed(code, operands)?;
                match self.value(array, inner)? {
                    Value::Array(items) => Ok(Value::I64(items.len() as i64)),
                    Value::Unknown => Ok(Value::Unknown),
                    _ => Err(DecodeError::OperandType { opcode: code }),
                }
            }
            opcode::MAP_CREATE => {
                fixed::<0>(code, operands)?;
                Ok(Value::Map(BTreeMap::new()))
            }
            opcode::MAP_SET => self.map_set(operands, inner),
            opcode::CURRENT_TIME_MS => {
                fixed::<0>(code, operands)?;
                Ok(self.current_time_ms.map_or(Value::Unknown, Value::I64))
            }
            other => Err(DecodeError::UnsupportedOpcode(other)),
        }
    }

    fn integer(
        &mut self,
        code: u64,
        node: &Json,
        depth: usize,
    ) -> Result<Option<i64>, DecodeError> {
        match self.value(node, depth)? {
            Value::I64(value) => Ok(Some(value)),
            Value::Unknown => Ok(None),
            _ => Err(DecodeError::OperandType { opcode: code }),
        }
    }

    /// A collection may hold another only up to the step depth bound, so
    /// cloning, comparing and dropping values never recurse deeply.
    fn check_nesting(&mut self, item: &Value) -> Result<(), DecodeError> {
        self.charge(item.cost())?;
        if item.nesting() + 1 > self.limits.max_depth {
            return Err(DecodeError::ResourceLimit(Limit::Depth));
        }
        Ok(())
    }

    fn store_array(&mut self, operands: &[Json], depth: usize) -> Result<Value, DecodeError> {
        let code = opcode::STORE_ARRAY;
        let [first, count, source] = fixed(code, operands)?;
        let first = self.slot(code, first)?;
        let count = count
            .as_u64()
            .ok_or(DecodeError::OperandType { opcode: code })?;
        if count > self.limits.max_collection_len as u64 {
            return Err(DecodeError::ResourceLimit(Limit::Collection));
        }
        if count > 0
            && first
                .checked_add(count - 1)
                .is_none_or(|last| last > self.limits.max_slot)
        {
            return Err(DecodeError::ResourceLimit(Limit::Slot));
        }
        let result = self.value(source, depth)?;
        // An array result is spread across the slots. Any other result,
        // including an unknown procedure result, fills every slot.
        for offset in 0..count {
            let item = match &result {
                Value::Array(items) => usize::try_from(offset)
                    .ok()
                    .and_then(|index| items.get(index))
                    .cloned()
                    .unwrap_or(Value::Undefined),
                other => other.clone(),
            };
            self.charge(item.cost())?;
            self.slots.insert(first + offset, item);
        }
        Ok(Value::Undefined)
    }

    fn call(&mut self, operands: &[Json], depth: usize) -> Result<Value, DecodeError> {
        let code = opcode::CALL_STORED_PROCEDURE;
        let (name, arguments) = operands.split_first().ok_or(DecodeError::OperandCount {
            opcode: code,
            found: 0,
        })?;
        let name = name
            .as_str()
            .ok_or(DecodeError::OperandType { opcode: code })?;
        if !is_procedure_name(name) {
            return Err(DecodeError::InvalidProcedureName);
        }
        if !self.declared.contains(name) {
            return Err(DecodeError::UndeclaredProcedure(name.to_owned()));
        }
        if arguments.len() > self.limits.max_arguments {
            return Err(DecodeError::ResourceLimit(Limit::Arguments));
        }
        let mut args = Vec::with_capacity(arguments.len());
        for argument in arguments {
            args.push(self.value(argument, depth)?);
        }
        if self.out.calls.len() + self.out.not_taken.len() >= self.limits.max_calls {
            return Err(DecodeError::ResourceLimit(Limit::Calls));
        }
        let call = ProcedureCall {
            name: name.to_owned(),
            args,
            guarded_by_local_state: self.mode != Mode::Followed,
        };
        match self.mode {
            Mode::NotTaken => self.out.not_taken.push(call),
            Mode::Followed | Mode::Assumed => self.out.calls.push(call),
        }
        // The result comes from the official client's database.
        Ok(Value::Unknown)
    }

    fn conditional(&mut self, operands: &[Json], depth: usize) -> Result<Value, DecodeError> {
        let (condition, then_arm, else_arm) = match operands {
            [condition, then_arm] => (condition, then_arm, None),
            [condition, then_arm, else_arm] => (
                condition,
                then_arm,
                Some(else_arm).filter(|arm| !arm.is_null()),
            ),
            _ => {
                return Err(DecodeError::OperandCount {
                    opcode: opcode::IF,
                    found: operands.len(),
                });
            }
        };
        let condition = self.value(condition, depth)?;
        match truth(&condition)? {
            Some(true) => self.arm(then_arm, depth)?,
            Some(false) => {
                if let Some(else_arm) = else_arm {
                    self.arm(else_arm, depth)?;
                }
            }
            None => self.undecided(then_arm, else_arm, depth)?,
        }
        Ok(Value::Undefined)
    }

    /// Follow the `then` arm under an assumption, then dry-run the `else`
    /// arm from the slot state that held before the condition.
    fn undecided(
        &mut self,
        then_arm: &Json,
        else_arm: Option<&Json>,
        depth: usize,
    ) -> Result<(), DecodeError> {
        let outer = self.mode;
        let before = match else_arm {
            Some(_) => {
                let cost = self.slots.values().map(Value::cost).sum();
                self.charge(cost)?;
                Some(self.slots.clone())
            }
            None => None,
        };
        if outer == Mode::Followed {
            self.mode = Mode::Assumed;
        }
        let followed = self.arm(then_arm, depth);
        self.mode = outer;
        followed?;
        if let (Some(else_arm), Some(before)) = (else_arm, before) {
            let after = std::mem::replace(&mut self.slots, before);
            self.mode = Mode::NotTaken;
            let dry_run = self.arm(else_arm, depth);
            self.mode = outer;
            self.slots = after;
            dry_run?;
        }
        Ok(())
    }

    fn map_set(&mut self, operands: &[Json], depth: usize) -> Result<Value, DecodeError> {
        let code = opcode::MAP_SET;
        let [target, key, item] = fixed(code, operands)?;
        let map = self.value(target, depth)?;
        let key = self.value(key, depth)?;
        let item = self.value(item, depth)?;
        let updated = match (map, key) {
            (Value::Map(mut members), Value::String(key)) => {
                if !members.contains_key(&key) && members.len() >= self.limits.max_collection_len {
                    return Err(DecodeError::ResourceLimit(Limit::Collection));
                }
                self.check_nesting(&item)?;
                members.insert(key, item);
                Value::Map(members)
            }
            (Value::Map(_) | Value::Unknown, Value::Unknown)
            | (Value::Unknown, Value::String(_)) => Value::Unknown,
            _ => return Err(DecodeError::OperandType { opcode: code }),
        };
        // The target already loaded successfully, so its slot is valid.
        if let Some(slot) = loaded_slot(target) {
            self.slots.insert(slot, updated);
        }
        Ok(Value::Undefined)
    }

    /// Count an opaque step without running it. Refuse it if a
    /// stored-procedure call is nested inside, so no call is lost.
    fn opaque(&mut self, code: u64, operands: &[Json], depth: usize) -> Result<Value, DecodeError> {
        for operand in operands {
            self.reject_hidden_calls(code, operand, depth)?;
        }
        self.out.opaque_steps += 1;
        Ok(if code == opcode::CALL_NATIVE_OPERATION {
            Value::Unknown
        } else {
            Value::Undefined
        })
    }

    fn reject_hidden_calls(
        &mut self,
        code: u64,
        node: &Json,
        depth: usize,
    ) -> Result<(), DecodeError> {
        self.enter(depth)?;
        match node {
            Json::Array(items) => {
                if items.first().and_then(Json::as_u64) == Some(opcode::CALL_STORED_PROCEDURE) {
                    return Err(DecodeError::HiddenProcedureCall { opcode: code });
                }
                for item in items {
                    self.reject_hidden_calls(code, item, depth + 1)?;
                }
            }
            Json::Object(members) => {
                for member in members.values() {
                    self.reject_hidden_calls(code, member, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn fixed<const N: usize>(code: u64, operands: &[Json]) -> Result<&[Json; N], DecodeError> {
    operands.try_into().map_err(|_| DecodeError::OperandCount {
        opcode: code,
        found: operands.len(),
    })
}

/// The slot a `[2, slot]` step reads, if `node` is one.
fn loaded_slot(node: &Json) -> Option<u64> {
    match node.as_array()?.as_slice() {
        [load, slot] if load.as_u64() == Some(opcode::LOAD) => slot.as_u64(),
        _ => None,
    }
}

/// `None` when the value depends on client-local state.
fn truth(value: &Value) -> Result<Option<bool>, DecodeError> {
    match value {
        Value::Bool(value) => Ok(Some(*value)),
        Value::I64(value) => Ok(Some(*value != 0)),
        Value::Undefined | Value::Null => Ok(Some(false)),
        Value::Unknown => Ok(None),
        _ => Err(DecodeError::InvalidCondition),
    }
}

/// Strict decimal: an optional `-`, then ASCII digits only.
fn parse_i64(text: &str) -> Result<i64, DecodeError> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty()
        || text.len() > MAX_I64_TEXT
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(DecodeError::InvalidI64);
    }
    text.parse().map_err(|_| DecodeError::InvalidI64)
}

fn is_procedure_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_PROCEDURE_NAME
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}
