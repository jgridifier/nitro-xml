// SPDX-License-Identifier: MIT
//! The function list of Excel's Insert Function dialog: every function the calculation engine implements,
//! with its category and, where the formula-entry tooltip knows one, its argument list. The registry has no
//! descriptions, so none are listed.

use serde_json::{json, Value};

use super::signature;
use crate::formula::function_names;

/// Excel's category list, in the order its dialog shows them (after "Most Recently Used" and "All").
pub const CATEGORIES: &[&str] = &[
    "Financial",
    "Date & Time",
    "Math & Trig",
    "Statistical",
    "Lookup & Reference",
    "Database",
    "Text",
    "Logical",
    "Information",
    "Engineering",
    "Compatibility",
    "Web",
];

/// Which category lists each function, as Excel files them.
const MEMBERS: &[(&str, &str)] = &[
    ("Financial", "ACCRINT ACCRINTM AMORLINC COUPDAYBS COUPDAYS COUPDAYSNC COUPNCD COUPNUM COUPPCD CUMIPMT CUMPRINC DB DDB DISC DOLLARDE DOLLARFR DURATION EFFECT FV FVSCHEDULE INTRATE IPMT IRR ISPMT MDURATION MIRR NOMINAL NPER NPV PDURATION PMT PPMT PRICE PRICEDISC PRICEMAT PV RATE RECEIVED RRI SLN SYD TBILLEQ TBILLPRICE TBILLYIELD VDB XIRR XNPV YIELD YIELDDISC YIELDMAT"),
    ("Date & Time", "DATE DATEDIF DATEVALUE DAY DAYS DAYS360 EDATE EOMONTH HOUR ISOWEEKNUM MINUTE MONTH NETWORKDAYS NETWORKDAYS.INTL NOW SECOND TIME TIMEVALUE TODAY WEEKDAY WEEKNUM WORKDAY WORKDAY.INTL YEAR YEARFRAC"),
    ("Math & Trig", "ABS ACOS ACOSH ACOT ACOTH AGGREGATE ARABIC ASIN ASINH ATAN ATAN2 ATANH BASE CEILING CEILING.MATH CEILING.PRECISE COMBIN COMBINA COS COSH COT COTH CSC CSCH DECIMAL DEGREES EVEN EXP FACT FACTDOUBLE FLOOR FLOOR.MATH FLOOR.PRECISE GCD INT ISO.CEILING LCM LN LOG LOG10 MDETERM MINVERSE MMULT MOD MROUND MULTINOMIAL MUNIT ODD PI POWER PRODUCT QUOTIENT RADIANS RAND RANDARRAY RANDBETWEEN ROMAN ROUND ROUNDDOWN ROUNDUP SEC SECH SEQUENCE SERIESSUM SIGN SIN SINH SQRT SQRTPI SUBTOTAL SUM SUMIF SUMIFS SUMPRODUCT SUMSQ SUMX2MY2 SUMX2PY2 SUMXMY2 TAN TANH TRUNC"),
    ("Statistical", "AVEDEV AVERAGE AVERAGEA AVERAGEIF AVERAGEIFS BETA.DIST BETA.INV BINOM.DIST BINOM.DIST.RANGE BINOM.INV CHISQ.DIST CHISQ.DIST.RT CHISQ.INV CHISQ.INV.RT CHISQ.TEST CONFIDENCE.NORM CONFIDENCE.T CORREL COUNT COUNTA COUNTBLANK COUNTIF COUNTIFS COVARIANCE.P COVARIANCE.S DEVSQ EXPON.DIST F.DIST F.DIST.RT F.INV F.INV.RT F.TEST FISHER FISHERINV FORECAST.LINEAR FREQUENCY GAMMA GAMMA.DIST GAMMA.INV GAMMALN GAMMALN.PRECISE GAUSS GEOMEAN GROWTH HARMEAN HYPGEOM.DIST INTERCEPT KURT LARGE LINEST LOGEST LOGNORM.DIST LOGNORM.INV MAX MAXA MAXIFS MEDIAN MIN MINA MINIFS MODE.MULT MODE.SNGL NEGBINOM.DIST NORM.DIST NORM.INV NORM.S.DIST NORM.S.INV PEARSON PERCENTILE.EXC PERCENTILE.INC PERCENTRANK.EXC PERCENTRANK.INC PERMUT PERMUTATIONA PHI POISSON.DIST PROB QUARTILE.EXC QUARTILE.INC RANK.AVG RANK.EQ RSQ SKEW SKEW.P SLOPE SMALL STANDARDIZE STDEV.P STDEV.S STDEVA STDEVPA STEYX T.DIST T.DIST.2T T.DIST.RT T.INV T.INV.2T T.TEST TREND TRIMMEAN VAR.P VAR.S VARA VARPA WEIBULL.DIST Z.TEST"),
    ("Lookup & Reference", "ADDRESS ANCHORARRAY AREAS CHOOSE CHOOSECOLS CHOOSEROWS COLUMN COLUMNS DROP EXPAND FILTER FORMULATEXT HLOOKUP HSTACK HYPERLINK INDEX INDIRECT LOOKUP MATCH OFFSET ROW ROWS SINGLE SORT SORTBY TAKE TOCOL TOROW TRANSPOSE UNIQUE VLOOKUP VSTACK WRAPCOLS WRAPROWS XLOOKUP XMATCH"),
    ("Database", "DAVERAGE DCOUNT DCOUNTA DGET DMAX DMIN DPRODUCT DSTDEV DSTDEVP DSUM DVAR DVARP"),
    ("Text", "ARRAYTOTEXT CHAR CLEAN CODE CONCAT CONCATENATE DOLLAR EXACT FIND FINDB FIXED LEFT LEFTB LEN LENB LOWER MID MIDB NUMBERVALUE PROPER REGEXEXTRACT REGEXREPLACE REGEXTEST REPLACE REPLACEB REPT RIGHT RIGHTB SEARCH SEARCHB SUBSTITUTE T TEXT TEXTAFTER TEXTBEFORE TEXTJOIN TEXTSPLIT TRIM UNICHAR UNICODE UPPER VALUE VALUETOTEXT"),
    ("Logical", "AND BYCOL BYROW FALSE IF IFERROR IFNA IFS LAMBDA LET MAKEARRAY MAP NOT OR REDUCE SCAN SWITCH TRUE XOR"),
    ("Information", "CELL ERROR.TYPE ISBLANK ISERR ISERROR ISEVEN ISFORMULA ISLOGICAL ISNA ISNONTEXT ISNUMBER ISODD ISREF ISTEXT N NA SHEET SHEETS TYPE"),
    ("Engineering", "BIN2DEC BIN2HEX BIN2OCT BITAND BITLSHIFT BITOR BITRSHIFT BITXOR COMPLEX CONVERT DEC2BIN DEC2HEX DEC2OCT DELTA ERF ERF.PRECISE ERFC ERFC.PRECISE GESTEP HEX2BIN HEX2DEC HEX2OCT IMABS IMAGINARY IMARGUMENT IMCONJUGATE IMCOS IMCOSH IMCOT IMCSC IMCSCH IMDIV IMEXP IMLN IMLOG10 IMLOG2 IMPOWER IMPRODUCT IMREAL IMSEC IMSECH IMSIN IMSINH IMSQRT IMSUB IMSUM IMTAN OCT2BIN OCT2DEC OCT2HEX"),
    ("Compatibility", "BETADIST BETAINV BINOMDIST CHIDIST CHIINV CHITEST CONFIDENCE COVAR CRITBINOM EXPONDIST FDIST FINV FORECAST FTEST GAMMADIST GAMMAINV HYPGEOMDIST LOGINV LOGNORMDIST MODE NEGBINOMDIST NORMDIST NORMINV NORMSDIST NORMSINV PERCENTILE PERCENTRANK POISSON QUARTILE RANK STDEV STDEVP TDIST TINV TTEST VAR VARP WEIBULL ZTEST"),
    ("Web", "ENCODEURL"),
];

/// One function of the registry as the dialog lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionInfo {
    pub name: &'static str,
    pub category: &'static str,
    /// `SUM(number1, [number2], ...)`, for the functions whose arguments the formula-entry tooltip knows.
    pub syntax: Option<String>,
}

/// The category Excel files `name` (upper-case) under.
pub fn category_of(name: &str) -> Option<&'static str> {
    MEMBERS
        .iter()
        .find(|(_, names)| names.split(' ').any(|n| n == name))
        .map(|(category, _)| *category)
}

/// Every implemented function, alphabetical. A function the table does not file is listed under no category
/// (only "All" shows it) rather than dropped.
pub fn catalog() -> Vec<FunctionInfo> {
    function_names()
        .map(|name| FunctionInfo {
            name,
            category: category_of(name).unwrap_or(""),
            syntax: signature::params(name).map(|p| format!("{name}({})", p.join(", "))),
        })
        .collect()
}

/// The dialog's data: `{categories: [..], functions: [{name, category, syntax}]}`.
pub fn catalog_json() -> Value {
    let functions: Vec<Value> = catalog()
        .into_iter()
        .map(|f| json!({ "name": f.name, "category": f.category, "syntax": f.syntax }))
        .collect();
    json!({ "categories": CATEGORIES, "functions": functions })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_a_function_missing_from_its_category_or_listed_in_two() {
        // Catches: a new engine function never reaching a category in Insert Function, a typo'd name filing
        // nothing, or a function filed under two categories (it would list twice).
        let known: Vec<&str> = function_names().collect();
        let mut seen = std::collections::HashSet::new();
        for (category, names) in MEMBERS {
            assert!(
                CATEGORIES.contains(category),
                "{category} is not a listed category"
            );
            for name in names.split(' ') {
                assert!(
                    known.contains(&name),
                    "{name} is filed under {category} but the engine has no such function"
                );
                assert!(seen.insert(name), "{name} is filed twice");
            }
        }
        let unfiled: Vec<_> = known.iter().filter(|n| !seen.contains(*n)).collect();
        assert!(
            unfiled.is_empty(),
            "functions with no category: {unfiled:?}"
        );
    }

    #[test]
    fn catches_a_syntax_line_that_is_not_the_tooltips_argument_list() {
        // Catches: the dialog's syntax line drifting from the formula-entry tooltip, or a no-argument function
        // losing its parentheses.
        let list = catalog();
        let sum = list.iter().find(|f| f.name == "SUM").expect("SUM");
        assert_eq!(sum.syntax.as_deref(), Some("SUM(number1, [number2], ...)"));
        assert_eq!(sum.category, "Math & Trig");
        let pi = list.iter().find(|f| f.name == "PI").expect("PI");
        assert_eq!(pi.syntax.as_deref(), Some("PI()"));
        let sorted: Vec<_> = list.iter().map(|f| f.name).collect();
        assert!(sorted.windows(2).all(|w| w[0] <= w[1]), "alphabetical");
    }
}
