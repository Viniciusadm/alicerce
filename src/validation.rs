use crate::errors::{AppError, FieldErrors};
use validator::{Validate, ValidationError, ValidationErrors, ValidationErrorsKind};

pub fn validate<T: Validate>(value: &T) -> Result<(), AppError> {
    value.validate().map_err(AppError::from)
}

impl From<ValidationErrors> for FieldErrors {
    fn from(errors: ValidationErrors) -> Self {
        let mut fields = Self::new();
        collect(&errors, "", &mut fields);
        fields
    }
}

impl From<ValidationErrors> for AppError {
    fn from(errors: ValidationErrors) -> Self {
        Self::Fields(errors.into())
    }
}

fn collect(errors: &ValidationErrors, prefix: &str, fields: &mut FieldErrors) {
    for (name, kind) in errors.errors() {
        let path = join(prefix, name);
        match kind {
            ValidationErrorsKind::Field(errors) => {
                for error in errors {
                    fields.add(path.clone(), error.code.clone(), message(&path, error));
                }
            }
            ValidationErrorsKind::Struct(nested) => collect(nested, &path, fields),
            ValidationErrorsKind::List(items) => {
                for (index, nested) in items {
                    collect(nested, &join(&path, &index.to_string()), fields);
                }
            }
        }
    }
}

pub(crate) fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}.{name}")
    }
}

fn message(field: &str, error: &ValidationError) -> String {
    if let Some(message) = &error.message {
        return message.to_string();
    }
    let param = |name: &str| error.params.get(name).filter(|value| !value.is_null());
    match error.code.as_ref() {
        "required" => format!("{field} is required"),
        "email" => format!("{field} must be a valid email address"),
        "url" => format!("{field} must be a valid URL"),
        "must_match" => format!("{field} does not match"),
        "length" => match (param("equal"), param("min"), param("max")) {
            (Some(equal), _, _) => format!("{field} must have a length of {equal}"),
            (_, Some(min), Some(max)) => {
                format!("{field} must have a length between {min} and {max}")
            }
            (_, Some(min), None) => format!("{field} must have a length of at least {min}"),
            (_, None, Some(max)) => format!("{field} must have a length of at most {max}"),
            _ => format!("{field} has an invalid length"),
        },
        "range" => match (param("min"), param("max")) {
            (Some(min), Some(max)) => format!("{field} must be between {min} and {max}"),
            (Some(min), None) => format!("{field} must be at least {min}"),
            (None, Some(max)) => format!("{field} must be at most {max}"),
            _ => format!("{field} is out of range"),
        },
        _ => format!("{field} is invalid"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Validate)]
    struct Address {
        #[validate(length(min = 2))]
        city: String,
    }

    #[derive(Validate)]
    struct Signup {
        #[validate(email)]
        email: String,
        #[validate(length(min = 15, max = 128))]
        password: String,
        #[validate(range(min = 18))]
        age: u32,
        #[validate(length(min = 1, message = "tell us your name"))]
        name: String,
        #[validate(nested)]
        address: Address,
        #[validate(nested)]
        others: Vec<Address>,
    }

    fn address(city: &str) -> Address {
        Address { city: city.into() }
    }

    #[test]
    fn every_invalid_field_is_reported_with_its_path() {
        let signup = Signup {
            email: "nope".into(),
            password: "hunter2".into(),
            age: 3,
            name: String::new(),
            address: address("x"),
            others: vec![address("ok"), address("y")],
        };
        let Err(AppError::Fields(errors)) = validate(&signup) else {
            panic!("expected field errors");
        };
        let fields = errors.iter().map(|(field, _)| field).collect::<Vec<_>>();
        assert_eq!(
            fields,
            [
                "address.city",
                "age",
                "email",
                "name",
                "others.1.city",
                "password"
            ]
        );
        assert_eq!(errors.get("email")[0].code, "email");
        assert_eq!(errors.get("age")[0].message, "age must be at least 18");
        assert_eq!(errors.get("name")[0].message, "tell us your name");
        assert_eq!(
            errors.get("password")[0].message,
            "password must have a length between 15 and 128"
        );
        assert!(!format!("{errors:?}").contains("hunter2"));
    }
}
