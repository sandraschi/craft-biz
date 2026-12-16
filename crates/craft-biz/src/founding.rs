//! Company founding knowledge shared by SetupCraft and SMBCraft: the three
//! jurisdictions (AT, UK, US) with their currencies, legal-form guides with
//! step checklists per founder mode, employer cost (AT 14x salaries plus
//! Lohnnebenkosten), convertible note / SAFE dilution and grant programs.
//!
//! Moved here from smbcraft-core (2026-12-16) so the founding desk can live in
//! SetupCraft while SMBCraft keeps reading the same tables. Types and serde
//! names are unchanged, so stored SMBCraft workspaces keep loading.
//!
//! Orientation only -- not legal, tax, or accounting advice. Founders should
//! confirm entity choice, tax elections, and filings with a local Notar /
//! Steuerberater / Solicitor / CPA.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Jurisdiction {
    #[default]
    Austria,
    UnitedKingdom,
    UnitedStates,
}

impl Jurisdiction {
    pub const ALL: [Jurisdiction; 3] = [
        Jurisdiction::Austria,
        Jurisdiction::UnitedKingdom,
        Jurisdiction::UnitedStates,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Austria => "AT",
            Self::UnitedKingdom => "UK",
            Self::UnitedStates => "US",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Austria => "Austria (AT)",
            Self::UnitedKingdom => "United Kingdom (UK)",
            Self::UnitedStates => "United States (US)",
        }
    }

    pub fn default_currency(self) -> CurrencyCode {
        match self {
            Self::Austria => CurrencyCode::Eur,
            Self::UnitedKingdom => CurrencyCode::Gbp,
            Self::UnitedStates => CurrencyCode::Usd,
        }
    }

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw
            .trim()
            .to_ascii_lowercase()
            .replace(['-', '_', ' '], "")
            .as_str()
        {
            "at" | "austria" | "oesterreich" | "österreich" => Some(Self::Austria),
            "uk" | "gb" | "unitedkingdom" | "britain" => Some(Self::UnitedKingdom),
            "us" | "usa" | "unitedstates" | "america" => Some(Self::UnitedStates),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CurrencyCode {
    #[default]
    Eur,
    Gbp,
    Usd,
}

impl CurrencyCode {
    pub const ALL: [CurrencyCode; 3] = [CurrencyCode::Eur, CurrencyCode::Gbp, CurrencyCode::Usd];

    pub fn code(self) -> &'static str {
        match self {
            Self::Eur => "EUR",
            Self::Gbp => "GBP",
            Self::Usd => "USD",
        }
    }

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "EUR" | "EURO" => Some(Self::Eur),
            "GBP" | "POUND" => Some(Self::Gbp),
            "USD" | "DOLLAR" => Some(Self::Usd),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FounderMode {
    Solo,
    StartupWithMates,
}

impl FounderMode {
    pub const ALL: [FounderMode; 2] = [FounderMode::Solo, FounderMode::StartupWithMates];

    pub fn label(self) -> &'static str {
        match self {
            Self::Solo => "Solo / Einzelfirma",
            Self::StartupWithMates => "Startup with Mates",
        }
    }

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw
            .trim()
            .to_ascii_lowercase()
            .replace(['-', '_', ' '], "")
            .as_str()
        {
            "solo" | "einzelfirma" | "epu" | "sole" | "freelancer" => Some(Self::Solo),
            "startup" | "mates" | "startupwithmates" | "team" | "cofounders" | "company" => {
                Some(Self::StartupWithMates)
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FoundingStep {
    pub id: &'static str,
    pub title: &'static str,
    pub authority: &'static str,
    pub timing: &'static str,
    pub detail: &'static str,
    pub critical: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LegalFormGuide {
    pub id: &'static str,
    pub country: Jurisdiction,
    pub mode: FounderMode,
    pub name: &'static str,
    pub short_name: &'static str,
    pub min_capital: &'static str,
    pub liability: &'static str,
    pub tax_and_social: &'static str,
    pub accounting: &'static str,
    pub best_for: &'static str,
    pub watch_outs: &'static str,
    pub steps: &'static [FoundingStep],
}

const AT_EPU_STEPS: &[FoundingStep] = &[
    FoundingStep {
        id: "at_epu_wko",
        title: "Register trade license (Gewerbeanmeldung) at WKO / GISA",
        authority: "WKO / Bezirksverwaltungsbehoerde (GISA)",
        timing: "Day 1 (before invoicing)",
        detail: "Choose regulated vs free trade (Freies Gewerbe e.g. IT services), check OENACE code, and activate NeuFoeG exemption if eligible.",
        critical: true,
    },
    FoundingStep {
        id: "at_epu_svs",
        title: "Register social insurance with SVS (GSVG)",
        authority: "SVS (Sozialversicherung der Selbststaendigen)",
        timing: "Within 1 month of starting",
        detail: "Check small-business exemption (Kleinunternehmer-Ausnahme) if annual profit/turnover stays under statutory limits, or set realistic provisional prepayments to avoid Year-3 back-payment shock.",
        critical: true,
    },
    FoundingStep {
        id: "at_epu_finanz",
        title: "Open FinanzOnline tax profile & decide VAT (Kleinunternehmer vs Regelbesteuerung)",
        authority: "Finanzamt Oesterreich (FinanzOnline)",
        timing: "Within 1 month (Verf24)",
        detail: "Decide between VAT-exempt Kleinunternehmerregelung or standard 20% VAT (worth it if you have B2B clients or high startup equipment purchases) and apply for UID (ATU) if needed.",
        critical: true,
    },
    FoundingStep {
        id: "at_epu_bank",
        title: "Open separate business bank account & set aside ~35-45% tax reserve",
        authority: "Austrian / SEPA Bank",
        timing: "Week 1",
        detail: "Even though not legally required for an Einzelunternehmen, a dedicated IBAN keeps BuchCraft bank CSV imports clean and prevents mixing personal groceries with business expenses.",
        critical: false,
    },
    FoundingStep {
        id: "at_epu_apps",
        title: "Configure BillCraft (invoices), BuchCraft (EAR/U30), and SpendCraft (Sec. 26 EStG)",
        authority: "SMBCraft",
        timing: "Week 1",
        detail: "Set your UID/tax status in BillCraft, map your bank CSV in BuchCraft, and log business mileage in SpendCraft Fahrtenbuch.",
        critical: false,
    },
];

const AT_FLEXCO_STEPS: &[FoundingStep] = &[
    FoundingStep {
        id: "at_flex_name",
        title: "Clear company name (Firmawortlaut) with WKO / Firmenbuch",
        authority: "WKO / Handelsgericht Wien (or local Landesgericht)",
        timing: "Week 1",
        detail: "Ensure distinct name + 'FlexCo' or 'FlexKapG' suffix. Confirm registered seat (Sitz) and corporate purpose (Unternehmensgegenstand).",
        critical: true,
    },
    FoundingStep {
        id: "at_flex_contract",
        title: "Draft Articles of Association (Gesellschaftsvertrag) & founder equity split",
        authority: "Notar + Rechtsanwalt",
        timing: "Week 1-2",
        detail: "Agree share percentages, vesting/bad-leaver clauses, and whether to include Unternehmenswert-Anteile (employee equity shares). Requires Notariatsakt.",
        critical: true,
    },
    FoundingStep {
        id: "at_flex_bank",
        title: "Open 'in Gruendung (i.G.)' bank account & deposit Stammkapital (>= EUR 5,000 paid of EUR 10,000)",
        authority: "Austrian Bank",
        timing: "Before Notary signing",
        detail: "Obtain official bank confirmation (Einzahlungsbestaetigung) of paid-in cash capital; this is mandatory for the Firmenbuch filing.",
        critical: true,
    },
    FoundingStep {
        id: "at_flex_fb",
        title: "Notarize deed & file Firmenbuch registration",
        authority: "Notar -> Firmenbuchgericht",
        timing: "Week 2-3",
        detail: "Company legally comes into existence upon Firmenbuch entry (FN number). File NeuFoeG form to save court/notary fees where eligible.",
        critical: true,
    },
    FoundingStep {
        id: "at_flex_tax",
        title: "Register Gewerbe (GISA), FinanzOnline (KSt + UID + U30), and SVS/OEGK for directors",
        authority: "GISA / Finanzamt / SVS / OEGK",
        timing: "Immediately after FN entry",
        detail: "Clarify with Steuerberater whether managing directors are SVS (GSVG, >=25% or Sperrminoritaet) or OEGK (ASVG) insured. Register employees BEFORE first workday!",
        critical: true,
    },
];

const AT_GMBH_STEPS: &[FoundingStep] = &[
    FoundingStep {
        id: "at_gmbh_plan",
        title: "Choose GmbH (EUR 10k / 5k paid since 2024) vs FlexCo (same floor)",
        authority: "Notar + Steuerberater",
        timing: "Week 1",
        detail: "Since 1 Jan 2024 (GesRAEG 2023) the GmbH minimum is EUR 10,000 with EUR 5,000 paid in cash, and no new gruendungsprivilegierte GmbH can be founded. FlexCo has the same floor and suits later employee value shares.",
        critical: true,
    },
    FoundingStep {
        id: "at_gmbh_bank",
        title: "Open GmbH i.G. bank account & obtain Einzahlungsbestaetigung",
        authority: "Austrian Bank",
        timing: "Before Notary signing",
        detail: "Deposit at least EUR 5,000 (and at least half the Stammkapital) and get the stamped bank deposit certificate.",
        critical: true,
    },
    FoundingStep {
        id: "at_gmbh_notary",
        title: "Execute Notariatsakt & submit Firmenbuch filing",
        authority: "Notar -> Firmenbuchgericht",
        timing: "Week 2-3",
        detail: "Sign Gesellschaftsvertrag and Geschaeftsfuehrer specimen signatures; receive FN number upon court approval.",
        critical: true,
    },
    FoundingStep {
        id: "at_gmbh_post",
        title: "Complete GISA trade license, FinanzOnline (KSt/USt/UID), WiEReG beneficial owner & SVS/OEGK",
        authority: "GISA / FinanzOnline / BMF WiEReG",
        timing: "Within 4 weeks of FN",
        detail: "Do not forget the WiEReG beneficial ownership filing within 4 weeks of registration to avoid automatic penalties.",
        critical: true,
    },
];

const UK_SOLE_STEPS: &[FoundingStep] = &[
    FoundingStep {
        id: "uk_sole_hmrc",
        title: "Register as a Sole Trader with HMRC for Self Assessment (get UTR)",
        authority: "HMRC",
        timing: "By 5 October after the tax year you start",
        detail: "You receive a 10-digit Unique Taxpayer Reference (UTR). Trading income allowance is GBP 1,000/yr before registration.",
        critical: true,
    },
    FoundingStep {
        id: "uk_sole_vat",
        title: "Monitor UK VAT threshold (GBP 90,000 rolling 12-month turnover)",
        authority: "HMRC VAT / Making Tax Digital",
        timing: "Ongoing",
        detail: "Register within 30 days of crossing GBP 90,000 (or voluntarily earlier to reclaim input VAT). Keep digital records for MTD.",
        critical: false,
    },
    FoundingStep {
        id: "uk_sole_bank",
        title: "Open a dedicated UK business account & reserve ~25-35% for Income Tax + Class 4 NICs",
        authority: "UK Bank / EMI",
        timing: "Week 1",
        detail: "Plan for HMRC 'Payments on Account' (Jan 31 + Jul 31) in your first full tax year so the double-tax-bill surprise does not hit cashflow.",
        critical: true,
    },
    FoundingStep {
        id: "uk_sole_apps",
        title: "Use SpendCraft UK AMAP mileage (45p first 10k miles / 25p after) & BillCraft GBP invoicing",
        authority: "SMBCraft",
        timing: "Week 1",
        detail: "SpendCraft already calculates HMRC AMAP 2026 rates including +5p/mile passenger supplement.",
        critical: false,
    },
];

const UK_LTD_STEPS: &[FoundingStep] = &[
    FoundingStep {
        id: "uk_ltd_name",
        title: "Check Companies House name availability & register UK Ltd (IN01)",
        authority: "Companies House",
        timing: "Day 1 (usually 24h online)",
        detail: "Define SIC codes, registered office address, Model or bespoke Articles, initial share split (e.g. 100 ordinary shares at GBP 1), and PSC register.",
        critical: true,
    },
    FoundingStep {
        id: "uk_ltd_sha",
        title: "Sign Founders' Shareholders' Agreement & IP Assignment",
        authority: "Solicitor / ContractCraft",
        timing: "Week 1 (with mates)",
        detail: "Lock in vesting schedule (e.g. 4-year vesting, 1-year cliff), bad-leaver buyback rules, and ensure all pre-incorporation code/IP belongs to the Ltd.",
        critical: true,
    },
    FoundingStep {
        id: "uk_ltd_hmrc",
        title: "Activate Corporation Tax (within 3 months of trading) + PAYE if paying salaries",
        authority: "HMRC",
        timing: "Within 3 months of starting business",
        detail: "Set up PAYE scheme before first director/employee salary payment. Check SEIS/EIS advance assurance if raising UK angel investment.",
        critical: true,
    },
    FoundingStep {
        id: "uk_ltd_bank",
        title: "Open Ltd business bank account & deposit share capital",
        authority: "UK Bank",
        timing: "Week 1-2",
        detail: "Remember: a UK Ltd is a separate legal person. Never pay personal expenses from the company card without logging a Director's Loan Account entry.",
        critical: false,
    },
];

const US_LLC_STEPS: &[FoundingStep] = &[
    FoundingStep {
        id: "us_llc_state",
        title: "File Articles of Organization + appoint Registered Agent in your chosen State",
        authority: "Secretary of State (Home State / DE / WY)",
        timing: "Week 1",
        detail: "Tip: if operating physically in one state, forming in Delaware adds double state fees (foreign qualification). Solo founders usually form in their home state.",
        critical: true,
    },
    FoundingStep {
        id: "us_llc_ein",
        title: "Obtain Federal EIN from IRS (Form SS-4 online, free)",
        authority: "IRS",
        timing: "Immediately after state approval",
        detail: "Required to open a US business bank account, hire staff, and avoid giving your SSN on W-9 forms.",
        critical: true,
    },
    FoundingStep {
        id: "us_llc_oa",
        title: "Execute LLC Operating Agreement (critical if Multi-Member with mates)",
        authority: "Founders / Attorney",
        timing: "Week 1",
        detail: "Defines ownership %, capital contributions, profit/loss allocation, voting thresholds, and buyout rules.",
        critical: true,
    },
    FoundingStep {
        id: "us_llc_tax",
        title: "Set up Quarterly Estimated Taxes (Form 1040-ES) & 1099-NEC contractor W-9 tracking",
        authority: "IRS + State Dept of Revenue",
        timing: "Ongoing (Apr 15, Jun 15, Sep 15, Jan 15)",
        detail: "Collect a signed Form W-9 BEFORE paying any US contractor >= USD 600/yr. Track business miles in SpendCraft at IRS 2026 rates.",
        critical: false,
    },
];

const US_CCORP_STEPS: &[FoundingStep] = &[
    FoundingStep {
        id: "us_ccorp_de",
        title: "File Certificate of Incorporation in Delaware (authorized e.g. 10M shares @ $0.0001 par)",
        authority: "Delaware Division of Corporations",
        timing: "Week 1",
        detail: "Standard VC-ready structure. Pair with Bylaws, Initial Board Consent, and Stock Purchase Agreements for each co-founder.",
        critical: true,
    },
    FoundingStep {
        id: "us_ccorp_83b",
        title: "CRITICAL: Mail IRS Section 83(b) Election within 30 DAYS of stock grant!",
        authority: "IRS (Certified Mail + Return Receipt)",
        timing: "HARD 30-DAY DEADLINE from grant date",
        detail: "Missing the 30-day 83(b) filing window when founders have vesting stock cannot be cured and can trigger massive phantom tax bills on future valuation.",
        critical: true,
    },
    FoundingStep {
        id: "us_ccorp_ein",
        title: "Obtain IRS EIN, open US corporate bank account & deposit founder par-value purchase",
        authority: "IRS + US Bank",
        timing: "Week 1-2",
        detail: "Each founder must actually pay the par-value purchase price (e.g. $400 for 4M shares) from their personal account to the corporate account to start the QSBS 5-year clock.",
        critical: true,
    },
    FoundingStep {
        id: "us_ccorp_ip",
        title: "Sign PIIA (Proprietary Information & Inventions Agreement) for all founders & contractors",
        authority: "Corporate Counsel / ContractCraft",
        timing: "Day 1 of incorporation",
        detail: "Every line of code, design, and domain must be formally assigned to the C-Corp before investors conduct due diligence.",
        critical: true,
    },
    FoundingStep {
        id: "us_ccorp_qual",
        title: "Register Foreign Qualification in operating state + track DE Annual Franchise Tax",
        authority: "Operating State + Delaware",
        timing: "Month 1 / Annual Mar 1",
        detail: "Use the Assumed Par Value Capital Method when filing Delaware Franchise Tax so a 10M-share startup pays ~$400 instead of $85,000+.",
        critical: false,
    },
];

pub const LEGAL_FORMS: &[LegalFormGuide] = &[
    LegalFormGuide {
        id: "at_epu",
        country: Jurisdiction::Austria,
        mode: FounderMode::Solo,
        name: "Einzelunternehmen (EPU / Einzelfirma)",
        short_name: "Einzelunternehmen",
        min_capital: "EUR 0 (no share capital)",
        liability: "Unlimited personal liability (private assets at risk)",
        tax_and_social: "Progressive Income Tax (ESt), SVS (GSVG), optional Kleinunternehmerregelung VAT exemption or 20% USt",
        accounting: "Einnahmen-Ausgaben-Rechnung (EAR) up to EUR 700k/yr turnover (Bilanzierung above)",
        best_for: "Solo freelancers, consultants, software engineers, makers, and validating an idea fast with zero notary cost.",
        watch_outs: "Unlimited liability; Year-3 SVS back-payment spike if you do not reserve cash in Year 1-2.",
        steps: AT_EPU_STEPS,
    },
    LegalFormGuide {
        id: "at_flexco",
        country: Jurisdiction::Austria,
        mode: FounderMode::StartupWithMates,
        name: "Flexible Kapitalgesellschaft (FlexKapG / FlexCo)",
        short_name: "FlexCo (FlexKapG)",
        min_capital: "EUR 10,000 subscribed / EUR 5,000 paid in (permanent)",
        liability: "Limited to company assets (after Firmenbuch entry)",
        tax_and_social: "23% Corporate Tax (KoeSt) + 27.5% KESt on dividends; directors SVS (GSVG) or OEGK (ASVG)",
        accounting: "Double-entry bookkeeping (UGB Bilanzierung) + U30 monthly/quarterly VAT",
        best_for: "Austrian startups with co-founders & early hires (supports Unternehmenswert-Anteile employee shares; same EUR 10k / 5k floor as a GmbH since 2024).",
        watch_outs: "Requires Notariatsakt + annual UGB financial statements (higher ongoing Steuerberater cost than EPU).",
        steps: AT_FLEXCO_STEPS,
    },
    LegalFormGuide {
        id: "at_gmbh",
        country: Jurisdiction::Austria,
        mode: FounderMode::StartupWithMates,
        name: "Gesellschaft mit beschraenkter Haftung (GmbH)",
        short_name: "GmbH",
        min_capital: "EUR 10,000 (EUR 5,000 paid in cash), since 1 Jan 2024",
        liability: "Limited to company assets (after Firmenbuch entry)",
        tax_and_social: "23% Corporate Tax (KoeSt) + 27.5% KESt on dividends; minimum KoeSt EUR 500/yr",
        accounting: "Double-entry bookkeeping (UGB Bilanzierung) + U30 VAT",
        best_for: "Established B2B / industrial teams or conservative investors preferring classic Austrian GmbH optics.",
        watch_outs: "Founding needs a notary act; EUR 5k cash is tied up at founding. Older guides still quote the pre-2024 EUR 35k floor and the abolished Gruendungsprivilegierung.",
        steps: AT_GMBH_STEPS,
    },
    LegalFormGuide {
        id: "uk_sole",
        country: Jurisdiction::UnitedKingdom,
        mode: FounderMode::Solo,
        name: "UK Sole Trader",
        short_name: "Sole Trader",
        min_capital: "GBP 0",
        liability: "Unlimited personal liability",
        tax_and_social: "HMRC Self Assessment Income Tax + Class 4 NICs; VAT mandatory above GBP 90,000 rolling turnover",
        accounting: "Cash basis (default) or traditional accrual; Making Tax Digital (MTD) digital records",
        best_for: "Solo UK consultants, contractors, and side-businesses wanting instant launch with minimal admin.",
        watch_outs: "No separation between personal & business liability; HMRC Payments on Account in Year 2.",
        steps: UK_SOLE_STEPS,
    },
    LegalFormGuide {
        id: "uk_ltd",
        country: Jurisdiction::UnitedKingdom,
        mode: FounderMode::StartupWithMates,
        name: "Private Company Limited by Shares (UK Ltd)",
        short_name: "UK Ltd",
        min_capital: "GBP 1+ (typically GBP 100 across 100 shares)",
        liability: "Limited to unpaid share amount",
        tax_and_social: "Corporation Tax (19%-25%), PAYE for salaries + dividend tax, R&D / SEIS / EIS eligible",
        accounting: "Statutory annual accounts (Companies House + HMRC CT600) + Confirmation Statement",
        best_for: "UK startups with co-founders, UK angel investors (SEIS/EIS), or B2B contracts requiring limited liability.",
        watch_outs: "Strict separation of company funds (Director's Loan Account rules); annual Confirmation Statement & CT600 deadlines.",
        steps: UK_LTD_STEPS,
    },
    LegalFormGuide {
        id: "us_llc",
        country: Jurisdiction::UnitedStates,
        mode: FounderMode::Solo,
        name: "US Single-Member LLC (or Sole Proprietorship)",
        short_name: "US LLC (Solo)",
        min_capital: "USD 0 state statutory minimum (state filing fee ~$50-$500)",
        liability: "Limited liability shield (when corporate formalities & separate bank account are maintained)",
        tax_and_social: "Pass-through (Schedule C on Form 1040) + Self-Employment tax (15.3%); quarterly 1040-ES",
        accounting: "Cash or accrual; IRS mileage + Form W-9 / 1099-NEC contractor reporting",
        best_for: "US solo founders, agencies, and bootstrapped SaaS wanting liability protection with simple pass-through taxes.",
        watch_outs: "Commingling personal & LLC funds pierces the corporate veil; some states (e.g. CA $800) have steep annual LLC fees.",
        steps: US_LLC_STEPS,
    },
    LegalFormGuide {
        id: "us_multi_llc",
        country: Jurisdiction::UnitedStates,
        mode: FounderMode::StartupWithMates,
        name: "US Multi-Member LLC",
        short_name: "Multi-Member LLC",
        min_capital: "USD 0 statutory minimum; capital per Operating Agreement",
        liability: "Limited liability for members",
        tax_and_social: "Partnership pass-through (Form 1065 + Schedule K-1 per founder); optional S-Corp election later",
        accounting: "Member capital accounts + K-1 tax packages by March 15",
        best_for: "US small teams, consultancies, or revenue-sharing startups not raising institutional VC.",
        watch_outs: "VC funds rarely invest in LLCs (prefer Delaware C-Corp); K-1 taxes apply even if profits stay in the company.",
        steps: US_LLC_STEPS,
    },
    LegalFormGuide {
        id: "us_de_ccorp",
        country: Jurisdiction::UnitedStates,
        mode: FounderMode::StartupWithMates,
        name: "Delaware C-Corporation (VC-Ready Startup)",
        short_name: "Delaware C-Corp",
        min_capital: "Nominal par value (e.g. $0.0001/share); state filing + registered agent",
        liability: "Limited corporate liability",
        tax_and_social: "21% Federal Corporate Tax + W-2 payroll for founders; QSBS (Sec. 1202) capital-gains exclusion eligible",
        accounting: "Accrual GAAP recommended for VC diligence; DE Franchise Tax (Mar 1) + IRS Form 1120",
        best_for: "High-growth startups with co-founders raising angel/VC rounds, issuing 409A stock options, or targeting US accelerators.",
        watch_outs: "30-day IRS Section 83(b) election is a hard non-negotiable deadline! Foreign-qualify in your home state if operating outside DE.",
        steps: US_CCORP_STEPS,
    },
];

pub fn forms_for(country: Jurisdiction, mode: FounderMode) -> Vec<&'static LegalFormGuide> {
    LEGAL_FORMS
        .iter()
        .filter(|f| f.country == country && f.mode == mode)
        .collect()
}

pub fn find_form(form_id: &str) -> Option<&'static LegalFormGuide> {
    LEGAL_FORMS
        .iter()
        .find(|f| f.id.eq_ignore_ascii_case(form_id.trim()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EmployerCostEstimate {
    pub monthly_gross_cents: i64,
    pub payments_per_year: i64,
    pub annual_gross_cents: i64,
    pub employer_oncost_cents: i64,
    pub annual_total_cents: i64,
    pub monthly_true_burn_cents: i64,
    pub hidden_uplift_pct: i64,
}

/// Compute true annual and monthlyized employer cost for one hire.
/// - Austria (`AT`): 14x monthly gross (incl. Urlaubs- & Weihnachtsgeld) + ~30.1% Lohnnebenkosten
///   (OEGK employer share, DB, DZ, Kommunalsteuer, BV-Kasse, UV).
///   Geringfuegig (`geringfuegig == true`): 14x gross + ~20.9% (UV + pauschalierte DG-Abgabe + BV).
/// - United Kingdom (`UK`): 12x gross + ~18.0% (Employer NIC 15% + 3% auto-enrolment pension).
/// - United States (`US`): 12x gross + ~12.0% (FICA 7.65% + FUTA/SUTA + basic payroll overhead).
pub fn estimate_employer_cost(
    country: Jurisdiction,
    monthly_gross_cents: i64,
    geringfuegig: bool,
) -> EmployerCostEstimate {
    let gross = monthly_gross_cents.max(0);
    let (payments, oncost_bps) = match country {
        Jurisdiction::Austria if geringfuegig => (14_i64, 2090_i64),
        Jurisdiction::Austria => (14_i64, 3010_i64),
        Jurisdiction::UnitedKingdom => (12_i64, 1800_i64),
        Jurisdiction::UnitedStates => (12_i64, 1200_i64),
    };
    let annual_gross = gross.saturating_mul(payments);
    let employer_oncost = annual_gross.saturating_mul(oncost_bps) / 10_000;
    let annual_total = annual_gross.saturating_add(employer_oncost);
    let monthly_true_burn = annual_total / 12;
    let naive_annual = gross.saturating_mul(12);
    let hidden_uplift_pct = if naive_annual > 0 {
        ((annual_total - naive_annual).saturating_mul(100)) / naive_annual
    } else {
        0
    };
    EmployerCostEstimate {
        monthly_gross_cents: gross,
        payments_per_year: payments,
        annual_gross_cents: annual_gross,
        employer_oncost_cents: employer_oncost,
        annual_total_cents: annual_total,
        monthly_true_burn_cents: monthly_true_burn,
        hidden_uplift_pct,
    }
}

/// Convertible Note (Wandeldarlehen) / SAFE dilution simulation.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct DilutionEstimate {
    pub effective_valuation_cents: i64,
    pub angel_ownership_pct: f64,
    pub founders_retained_pct: f64,
    pub conversion_mechanism: &'static str,
}

/// Simulate how a Wandeldarlehen / SAFE converts at a priced seed round.
pub fn simulate_convertible_dilution(
    principal_cents: i64,
    valuation_cap_cents: i64,
    discount_pct: f64,
    priced_pre_money_cents: i64,
) -> DilutionEstimate {
    let principal = principal_cents.max(0) as f64;
    let cap = valuation_cap_cents.max(1) as f64;
    let pre = priced_pre_money_cents.max(1) as f64;
    let disc = discount_pct.clamp(0.0, 50.0) / 100.0;
    let discounted_pre = pre * (1.0 - disc);
    let (eff, mech) = if cap <= discounted_pre {
        (cap, "Valuation Cap applies")
    } else {
        (discounted_pre, "Discount applies")
    };
    let post = eff + principal;
    let angel_pct = if post > 0.0 {
        (principal / post) * 100.0
    } else {
        0.0
    };
    DilutionEstimate {
        effective_valuation_cents: eff.round() as i64,
        angel_ownership_pct: (angel_pct * 100.0).round() / 100.0,
        founders_retained_pct: ((100.0 - angel_pct) * 100.0).round() / 100.0,
        conversion_mechanism: mech,
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct GrantProgram {
    pub id: &'static str,
    pub country: Jurisdiction,
    pub name: &'static str,
    pub agency: &'static str,
    pub funding_range: &'static str,
    pub equity_free: bool,
    pub focus: &'static str,
}

pub const GRANT_PROGRAMS: &[GrantProgram] = &[
    GrantProgram {
        id: "at_ffg_basis",
        country: Jurisdiction::Austria,
        name: "FFG Basisprogramm",
        agency: "FFG (Austrian Research Promotion Agency)",
        funding_range: "Up to 50-70% R&D project costs (grant + low-interest loan)",
        equity_free: true,
        focus: "Hardware, robotics, embedded systems, deep-tech R&D prototypes (rolling submission).",
    },
    GrantProgram {
        id: "at_aws_preseed",
        country: Jurisdiction::Austria,
        name: "AWS Preseed / Seedfinancing Deep Tech",
        agency: "Austria Wirtschaftsservice (aws)",
        funding_range: "EUR 200k (Preseed) to EUR 800k (Seed) non-repayable grant",
        equity_free: true,
        focus: "High-tech Austrian startups pre-incorporation or early stage with strong IP/hardware moat.",
    },
    GrantProgram {
        id: "at_waw_vienna",
        country: Jurisdiction::Austria,
        name: "Wirtschaftsagentur Wien (Innovation & Gruendung)",
        agency: "Vienna Business Agency",
        funding_range: "EUR 25k - EUR 200k grant (up to 50% quote)",
        equity_free: true,
        focus: "Vienna-based startups building physical products, workshops, or R&D collaborations.",
    },
    GrantProgram {
        id: "uk_innovate_smart",
        country: Jurisdiction::UnitedKingdom,
        name: "Innovate UK Smart Grants & R&D Tax Relief",
        agency: "Innovate UK / HMRC",
        funding_range: "GBP 100k - GBP 2M + R&D tax credit",
        equity_free: true,
        focus: "Game-changing R&D, hardware, robotics, and engineering innovations by UK Ltds.",
    },
    GrantProgram {
        id: "us_sbir_sttr",
        country: Jurisdiction::UnitedStates,
        name: "NSF / DoD SBIR & STTR Phase I/II",
        agency: "US Federal Agencies (NSF, DoD, NIH)",
        funding_range: "USD 275k (Phase I) -> USD 1M+ (Phase II)",
        equity_free: true,
        focus: "US-owned small businesses building deep-tech hardware, robotics, and scientific instruments.",
    },
];

pub fn grants_for(country: Jurisdiction) -> Vec<&'static GrantProgram> {
    GRANT_PROGRAMS
        .iter()
        .filter(|g| g.country == country)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serde_names_stay_what_smbcraft_stored() {
        let j = serde_json::to_string(&Jurisdiction::UnitedKingdom).unwrap_or_default();
        assert_eq!(j, "\"united_kingdom\"");
        let c: CurrencyCode = serde_json::from_str("\"gbp\"").unwrap_or_default();
        assert_eq!(c, CurrencyCode::Gbp);
        let m = serde_json::to_string(&FounderMode::StartupWithMates).unwrap_or_default();
        assert_eq!(m, "\"startup_with_mates\"");
    }

    #[test]
    fn every_country_and_mode_has_a_form_with_steps() {
        for country in Jurisdiction::ALL {
            for mode in FounderMode::ALL {
                let forms = forms_for(country, mode);
                assert!(!forms.is_empty(), "{country:?} {mode:?}");
                assert!(forms.iter().all(|f| !f.steps.is_empty()));
            }
            assert!(!grants_for(country).is_empty(), "{country:?}");
        }
        assert_eq!(find_form(" AT_GMBH ").map(|f| f.id), Some("at_gmbh"));
    }

    #[test]
    fn employer_cost_and_dilution_math() {
        let at = estimate_employer_cost(Jurisdiction::Austria, 300_000, false);
        assert_eq!(at.payments_per_year, 14);
        assert_eq!(at.annual_gross_cents, 4_200_000);
        assert_eq!(at.employer_oncost_cents, 4_200_000 * 3010 / 10_000);
        let d = simulate_convertible_dilution(10_000_000, 200_000_000, 20.0, 400_000_000);
        assert_eq!(d.conversion_mechanism, "Valuation Cap applies");
        assert!((d.angel_ownership_pct + d.founders_retained_pct - 100.0).abs() < 0.02);
    }
}
